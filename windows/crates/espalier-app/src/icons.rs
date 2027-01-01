// Icons: Lucide's (assets/icons, ISC), standing in for the SF Symbols the
// Mac app draws, which Apple licenses only for its own platforms. Each
// icon names the symbol it replaces. They're compiled into the app and
// drawn in the current text color.

use std::borrow::Cow;

use gpui::{px, svg, AssetSource, Hsla, Result, SharedString, Styled, Svg};

macro_rules! icons {
    ($($variant:ident => $file:literal, $symbol:literal;)*) => {
        /// An icon, by the SF Symbol it replaces. The list covers the Mac
        /// app's symbols, some for views still to come.
        #[allow(dead_code)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon { $($variant,)* }

        impl Icon {
            /// The icon's asset path.
            pub fn path(self) -> &'static str {
                match self { $(Icon::$variant => concat!("icons/", $file, ".svg"),)* }
            }

            /// The SF Symbol this icon replaces.
            #[allow(dead_code)]
            pub fn sf_symbol(self) -> &'static str {
                match self { $(Icon::$variant => $symbol,)* }
            }
        }

        /// Serves the bundled icons to GPUI.
        pub struct Assets;

        impl AssetSource for Assets {
            fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
                Ok(match path {
                    $(concat!("icons/", $file, ".svg") => Some(Cow::Borrowed(
                        include_bytes!(concat!("../assets/icons/", $file, ".svg")).as_slice(),
                    )),)*
                    _ => None,
                })
            }

            fn list(&self, path: &str) -> Result<Vec<SharedString>> {
                Ok([$(concat!("icons/", $file, ".svg"),)*]
                    .into_iter()
                    .filter(|p| p.starts_with(path))
                    .map(SharedString::from)
                    .collect())
            }
        }
    };
}

icons! {
    // Places (PlaceIdentity).
    Changes => "diff", "plus.forwardslash.minus";
    History => "rotate-ccw-clock", "clock.arrow.circlepath";
    Branch => "git-branch", "arrow.trianglehead.branch";
    Tag => "tag", "tag";
    House => "house", "house";
    Eye => "eye", "eye";
    Book => "book", "book.closed";
    ArrowRight => "arrow-right", "arrow.forward";
    ChangingNow => "pencil-line", "pencil.line";
    Waiting => "clock", "clock";
    Server => "server", "server.rack";
    Stashes => "inbox", "tray.full";
    Remotes => "cloud", "cloud";
    Worktrees => "layers", "square.stack.3d.up";
    // Controls.
    Folder => "folder", "folder";
    ChevronRight => "chevron-right", "chevron.right";
    ChevronDown => "chevron-down", "chevron.down";
    ChevronUp => "chevron-up", "chevron.up";
    ChevronUpDown => "chevrons-up-down", "chevron.up.chevron.down";
    Search => "search", "magnifyingglass";
    ArrowUp => "arrow-up", "arrow.up";
    ArrowDown => "arrow-down", "arrow.down";
    More => "circle-ellipsis", "ellipsis.circle";
    Info => "info", "info.circle";
    Filter => "list-filter", "line.3.horizontal.decrease";
    SimpleList => "list", "list.bullet";
    Graph => "waypoints", "point.3.connected.trianglepath.dotted";
    Plus => "plus", "plus";
    Sidebar => "panel-left", "sidebar.left";
    Copy => "copy", "doc.on.doc";
    Merge => "git-merge", "arrow.triangle.merge";
    Reload => "rotate-cw", "arrow.clockwise";
    Fetch => "refresh-cw", "arrow.trianglehead.2.clockwise.rotate.90";
    NoUpstream => "circle-dashed", "circle.dashed";
    ForcePush => "triangle-exclamation-point", "exclamationmark.arrow.trianglehead.counterclockwise.rotate.90";
    Busy => "loader-circle", "ArcProgress";
    Key => "key-round", "key.fill";
    Locked => "lock", "lock.fill";
    UpstreamGone => "cloud-off", "icloud.slash";
    RemoteBranches => "network", "network";
    DetachedHead => "circle-dot", "smallcircle.filled.circle";
    Hidden => "eye-off", "eye.slash";
    StatusClean => "circle-check", "checkmark.circle.fill";
    StatusWarning => "triangle-exclamation-point", "exclamationmark.triangle.fill";
    StatusInvalid => "circle-x", "xmark.circle.fill";
    Alert => "circle-exclamation-point", "exclamationmark.circle.fill";
    StatusUnknown => "circle-question-mark", "questionmark.circle.fill";
    OpenExternally => "external-link", "arrow.up.forward.app";
    // Get Started and the repository popover.
    WatchFolder => "folder-plus", "folder.badge.plus";
    CloneRepository => "circle-arrow-down", "arrow.down.circle";
    CreateRepository => "circle-plus", "plus.circle";
    DropFolder => "file-down", "arrow.down.doc";
    Remove => "trash", "trash";
    PullRequest => "git-pull-request", "arrow.triangle.pull";
    Check => "check", "checkmark";
    Undo => "undo-2", "arrow.uturn.backward";
    // Suggestions, and a repository that can't be shown.
    CloudUpload => "cloud-upload", "icloud.and.arrow.up";
    CircleArrowUp => "circle-arrow-up", "arrow.up.circle";
    Code => "code", "chevron.left.forwardslash.chevron.right";
    Browser => "compass", "safari";
    FileSearchFolder => "folder-search", "questionmark.folder";
    Untrusted => "shield-exclamation-point", "exclamationmark.shield";
    // Diffs and their messages.
    File => "file", "doc";
    FileSearch => "file-search", "doc.text.magnifyingglass";
    FileMore => "file-plus", "doc.badge.ellipsis";
    Rename => "file-pen-line", "rectangle.and.pencil.and.ellipsis";
    TextLines => "text-align-start", "text.alignleft";
    Equal => "equal", "equal";
    Photo => "image", "photo";
    Submodule => "package", "shippingbox";
    SquarePlus => "square-plus", "plus.square";
    SquareMinus => "square-minus", "minus.square";
    NoNewline => "ban", "nosign";
    Ellipsis => "ellipsis", "ellipsis";
    Pencil => "pencil", "pencil";
    Hint => "lightbulb", "lightbulb";
    Menu => "menu", "line.3.horizontal";
    Settings => "settings", "gearshape";
    Appearance => "paintbrush", "paintbrush.fill";
    Sparkles => "sparkles", "sparkles";
    Notifications => "bell", "bell.fill";
    Prompts => "message-square-text", "text.bubble.fill";
    Integrations => "hammer", "hammer.fill";
    Terminal => "terminal", "terminal";
    CoAuthors => "users", "person.2";
    Accounts => "circle-user", "person.fill";
    OpenLink => "arrow-up-right", "arrow.up.forward";
    Failed => "octagon-x", "xmark.octagon.fill";
    Document => "file-text", "doc.text";
    Skipped => "circle-slash", "minus.circle";
    TaskDone => "square-check", "checkmark.square.fill";
    // Windows' caption buttons.
    Minimize => "minus", "minus";
    Maximize => "square", "square";
    Close => "x", "xmark";
}

/// `icon` at `size` points in `color`. Lucide draws 2-point strokes on a
/// 24-point grid, scaled with the icon.
pub fn icon(icon: Icon, size: f32, color: Hsla) -> Svg {
    svg().path(icon.path()).size(px(size)).flex_shrink_0().text_color(color)
}
