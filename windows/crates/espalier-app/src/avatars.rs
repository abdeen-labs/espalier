// People's avatars (Avatar.swift, AvatarLoader.swift): a monogram at once,
// and the picture GitHub has over it when it comes. What was found is kept;
// what couldn't be asked for is tried again after five minutes.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use espalier_github::{enterprise_api_url, load_avatar, Avatar, AvatarUser, DOT_COM_API};
use gpui::{div, img, prelude::*, px, Context, Div, ImageFormat, ObjectFit, RenderImage, Window};

use crate::style::{sans, ThemeExt};
use crate::views::MainWindow;

const RETRY: Duration = Duration::from_secs(5 * 60);
const FADE: Duration = Duration::from_millis(150);
/// The most kept, and asked for at once.
const MOST_KEPT: usize = 2_000;
const MOST_LOADING: usize = 6;

enum Found {
    Loading,
    Picture(Arc<RenderImage>, Instant),
    None,
    Failed(Instant),
}

type Key = (AvatarUser, u32);

#[derive(Default)]
pub struct Avatars {
    found: RefCell<HashMap<Key, Found>>,
    /// What the last draw looked for.
    wanted: RefCell<Vec<Key>>,
    is_fading: Cell<bool>,
    scale: Cell<f32>,
    /// The accounts' keys the pictures were found with.
    accounts: Vec<String>,
}

fn decoded(bytes: Vec<u8>, svg: gpui::SvgRenderer) -> Option<Arc<RenderImage>> {
    let format = match image::guess_format(&bytes).ok()? {
        image::ImageFormat::Png => ImageFormat::Png,
        image::ImageFormat::Jpeg => ImageFormat::Jpeg,
        image::ImageFormat::Gif => ImageFormat::Gif,
        image::ImageFormat::WebP => ImageFormat::Webp,
        _ => return None,
    };
    gpui::Image::from_bytes(format, bytes).to_image_data(svg).ok()
}

impl MainWindow {
    /// The API of the open repository's server, when it's on GitHub.
    fn repository_endpoint(&self) -> Option<String> {
        let link = self.github.link.as_ref()?;
        if let Some(account) = &link.account {
            return Some(account.endpoint.clone());
        }
        Some(if link.web.starts_with("https://github.com/") { DOT_COM_API.into() } else { enterprise_api_url(&link.web) })
    }

    /// A commit's author or another by email, in the open repository.
    pub(crate) fn avatar(&self, name: &str, email: &str, size: f32) -> Div {
        self.avatar_of(AvatarUser { name: name.into(), email: email.into(), url: None, endpoint: self.repository_endpoint() }, size)
    }

    /// Someone GitHub told of, whose avatar's address it gave.
    pub(crate) fn github_avatar(&self, login: &str, url: &str, size: f32) -> Div {
        let url = (!url.is_empty()).then(|| url.to_string());
        self.avatar_of(AvatarUser { name: login.into(), email: String::new(), url, endpoint: self.repository_endpoint() }, size)
    }

    pub(crate) fn avatar_of(&self, user: AvatarUser, size: f32) -> Div {
        let t = &self.theme;
        // A monogram: the initials in white on the person's color, at 0.42 of
        // the size for two letters and 0.5 for one, medium.
        let tone = espalier_theme::monogram::color(&user.name, &user.email);
        let initials = espalier_theme::monogram::initials(&user.name, &user.email);
        let letters = if initials.chars().count() > 1 { 0.42 } else { 0.5 };
        let el = div()
            .relative()
            .flex_shrink_0()
            .size(px(size))
            .rounded_full()
            .bg(t.col(tone))
            .flex()
            .items_center()
            .justify_center()
            .text_color(gpui::white())
            .child(initials);
        let el = sans(el, t, size * letters / t.definition.fonts.text_scale, 500);
        let avatars = &self.avatars;
        let key = (user, (size * avatars.scale.get().max(1.)).ceil() as u32);
        match avatars.found.borrow().get(&key) {
            Some(Found::Picture(picture, since)) => {
                let shown = if crate::style::reduces_motion() { 1. } else { (since.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.) };
                if shown < 1. {
                    avatars.is_fading.set(true);
                }
                el.child(img(picture.clone()).absolute().top_0().left_0().size(px(size)).rounded_full().object_fit(ObjectFit::Cover).opacity(shown))
            }
            Some(Found::Failed(since)) if since.elapsed() > RETRY => {
                avatars.wanted.borrow_mut().push(key);
                el
            }
            Some(_) => el,
            None => {
                avatars.wanted.borrow_mut().push(key);
                el
            }
        }
    }

    /// Loads what this draw looks for once it's done.
    pub(crate) fn follow_avatars(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.avatars.scale.set(window.scale_factor());
        let accounts: Vec<String> = self.github.accounts.accounts().iter().map(|a| a.key()).collect();
        if self.avatars.accounts != accounts {
            self.avatars.accounts = accounts;
            self.avatars.found.borrow_mut().retain(|_, found| matches!(found, Found::Loading));
        }
        let this = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| {
            this.update(cx, |this, cx| this.load_wanted_avatars(cx)).ok();
        });
    }

    fn load_wanted_avatars(&mut self, cx: &mut Context<Self>) {
        if self.avatars.is_fading.take() {
            cx.notify();
        }
        let wanted = self.avatars.wanted.take();
        // A test asks nobody but its own canned answers.
        if wanted.is_empty() || (crate::is_test_run() && std::env::var_os("ESPALIER_TEST_GITHUB").is_none()) {
            return;
        }
        let mut found = self.avatars.found.borrow_mut();
        if found.len() > MOST_KEPT {
            found.retain(|_, f| matches!(f, Found::Loading));
        }
        let mut loading = found.values().filter(|f| matches!(f, Found::Loading)).count();
        for key in wanted {
            // The rest are looked for again once one of these comes.
            if loading == MOST_LOADING {
                break;
            }
            if matches!(found.get(&key), Some(Found::Loading | Found::Picture(..) | Found::None)) {
                continue;
            }
            found.insert(key.clone(), Found::Loading);
            loading += 1;
            let transport = self.github.transport.clone();
            let accounts = self.github.accounts.accounts().to_vec();
            let svg = cx.svg_renderer();
            let asked = key.clone();
            let task = cx.background_executor().spawn(async move {
                match load_avatar(&*transport, &accounts, &asked.0, asked.1) {
                    Avatar::Picture(bytes) => decoded(bytes, svg).map_or(Found::Failed(Instant::now()), |p| Found::Picture(p, Instant::now())),
                    Avatar::None => Found::None,
                    Avatar::Failed => Found::Failed(Instant::now()),
                }
            });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                this.update(cx, |this, cx| {
                    let result = if let Found::Picture(picture, _) = result { Found::Picture(picture, Instant::now()) } else { result };
                    this.avatars.found.borrow_mut().insert(key, result);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }
}
