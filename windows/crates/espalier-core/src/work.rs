// Pieces of work: each worktree of each listed repository, with the rules
// that say whether it needs the user, what it says first, and the order
// Home and the shelf show them in. Ported from EspalierCore's PieceOfWork,
// WorkBoard and WorktreeActivity. Times are seconds since 1970.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

/// How recently work changed to be changing now.
pub const CHANGING_NOW: i64 = 10 * 60;

/// Why a worktree needs the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    UncommittedChanges,
    CommitsToPush,
    StoppedOperation,
    PullRequestAttention,
    MergedReadyToCleanUp,
    CommitsToPull,
    BranchWithoutPullRequest,
}

/// A kind of activity in a worktree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Activity {
    Files,
    Head,
    Server,
    PullRequest,
}

/// How the shelf is arranged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Arrangement {
    #[default]
    RecentActivity,
    NeedsYou,
}

/// What counts, as Settings ▸ Home has it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkSettings {
    pub arrangement: Arrangement,
    pub activity: BTreeSet<Activity>,
    pub reasons: BTreeSet<Reason>,
}

impl Default for WorkSettings {
    fn default() -> Self {
        use Reason::*;
        Self {
            arrangement: Arrangement::default(),
            activity: [Activity::Files, Activity::Head, Activity::Server].into(),
            reasons: [UncommittedChanges, CommitsToPush, StoppedOperation, PullRequestAttention, MergedReadyToCleanUp].into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Operation {
    Rebase,
    Merge,
    CherryPick,
    Revert,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Head {
    Branch(String),
    Detached(String),
    /// A branch with no commits yet.
    Unborn(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Checks {
    None,
    Pending,
    Passing,
    Failing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenPull {
    pub number: u64,
    pub title: String,
    pub checks: Checks,
    pub changes_requested: bool,
    pub updated: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedPull {
    pub number: u64,
    /// The commit the branch was at when it merged.
    pub head: String,
    pub base: String,
    pub merged: Option<i64>,
}

/// How a branch's pull request is doing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pull {
    /// The branch is pushed, isn't the default one, and has none.
    None,
    Open(OpenPull),
    Merged(MergedPull),
}

/// What a worktree's last status told.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub head: Option<Head>,
    pub tip: Option<String>,
    pub upstream: Option<String>,
    /// None without an upstream.
    pub ahead_behind: Option<(u32, u32)>,
    pub changed_files: usize,
    pub conflicted_files: usize,
    pub operation: Option<Operation>,
    pub fingerprint: String,
    pub last_changed: Option<i64>,
    /// A few of the changed files, by path and status letter.
    pub sample: Vec<(String, char)>,
    /// The newest commits to push.
    pub unpushed: Vec<String>,
}

impl State {
    /// What happened in the worktree since `previous`.
    pub fn activity_since(&self, previous: &State) -> BTreeSet<Activity> {
        let mut kinds = BTreeSet::new();
        if self.fingerprint != previous.fingerprint {
            kinds.insert(Activity::Files);
        }
        let branch = |s: &State| match &s.head {
            Some(Head::Branch(name) | Head::Unborn(name)) => Some(name.clone()),
            _ => None,
        };
        let is_same_branch = branch(self) == branch(previous);
        if !is_same_branch || self.tip != previous.tip {
            kinds.insert(Activity::Head);
        }
        if let (Some((_, now)), Some((_, before))) = (self.ahead_behind, previous.ahead_behind) {
            if is_same_branch && self.upstream == previous.upstream && now > before {
                kinds.insert(Activity::Server);
            }
        }
        kinds
    }
}

/// What's remembered of a worktree, between launches too.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// None until a status has told.
    pub state: Option<State>,
    pub pull: Option<Pull>,
    /// When each kind of activity last happened.
    pub activity: BTreeMap<Activity, i64>,
    pub last_open: Option<i64>,
    /// The reasons it was dismissed with; none when it isn't.
    pub dismissed: BTreeSet<Reason>,
}

impl Record {
    /// Takes a new status. The first one is only kept; what differs from
    /// the last one is activity now.
    pub fn record(&mut self, state: State, is_open: bool, now: i64) {
        let kinds = self.state.as_ref().map(|previous| state.activity_since(previous)).unwrap_or_default();
        self.state = Some(state);
        self.happened(&kinds, is_open, now);
    }

    /// Activity of `kinds` happened now.
    pub fn happened(&mut self, kinds: &BTreeSet<Activity>, is_open: bool, now: i64) {
        for kind in kinds {
            self.activity.insert(*kind, now);
        }
        if is_open && !kinds.is_empty() {
            self.last_open = Some(now);
        }
        // Its own work changing ends a dismissal; commits arriving upstream
        // don't.
        if kinds.iter().any(|k| *k != Activity::Server) {
            self.dismissed.clear();
        }
    }

    /// It was opened, or left, now.
    pub fn opened(&mut self, now: i64) {
        self.last_open = Some(now);
    }

    fn latest(&self, kinds: &BTreeSet<Activity>) -> Option<i64> {
        self.activity.iter().filter(|(kind, _)| kinds.contains(kind)).map(|(_, time)| *time).max()
    }
}

/// A worktree to make a piece of work of.
#[derive(Clone, Debug)]
pub struct Input<'a> {
    /// The listed repository it's of, and the worktree: both unique.
    pub repository: &'a str,
    pub worktree: &'a str,
    pub title: &'a str,
    /// Whether it's the worktree the repository is listed at.
    pub is_current: bool,
    pub is_open: bool,
    pub record: Option<&'a Record>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    NeedsYou,
    ChangingNow(usize),
    WaitingOnChecks(u64),
    Quiet,
}

impl Phase {
    fn rank(self) -> u8 {
        match self {
            Phase::NeedsYou => 0,
            Phase::ChangingNow(_) | Phase::WaitingOnChecks(_) => 1,
            Phase::Quiet => 2,
        }
    }
}

/// What a card says first: the first of the reasons, in this order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Headline {
    OperationStopped(Operation, usize),
    ChecksFailing(OpenPull),
    ChangesRequested(OpenPull),
    FilesChanged(usize),
    CommitsToPush(u32),
    Merged(MergedPull),
    CommitsToPull(u32),
    PushedWithoutPullRequest,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub repository: String,
    pub worktree: String,
    pub title: String,
    pub needs_owner: bool,
    pub is_current: bool,
    pub is_open: bool,
    pub state: Option<State>,
    pub is_unseen: bool,
    pub latest_activity: Option<i64>,
    pub reasons: BTreeSet<Reason>,
    pub is_dismissed: bool,
    pub phase: Phase,
    pub headline: Option<Headline>,
}

/// The pieces of work of `inputs`, in their order. A linked worktree two
/// repositories list is the first one's, or its own repository's.
pub fn pieces_of_work(inputs: &[Input], settings: &WorkSettings, now: i64) -> Vec<Piece> {
    let mut claimed: HashSet<&str> = inputs.iter().filter(|i| i.is_current).map(|i| i.worktree).collect();
    let titles: HashSet<(&str, &str)> = inputs.iter().map(|i| (i.title, i.repository)).collect();
    inputs
        .iter()
        .filter(|i| i.is_current || claimed.insert(i.worktree))
        .map(|input| {
            let record = input.record;
            let state = record.and_then(|r| r.state.as_ref());
            let pull = record.and_then(|r| r.pull.as_ref());
            let reasons: BTreeSet<Reason> = state.map(|s| all_reasons(s, pull)).unwrap_or_default().intersection(&settings.reasons).copied().collect();
            let none = BTreeSet::new();
            let is_dismissed = !reasons.is_empty() && record.is_some_and(|r| reasons.is_subset(&r.dismissed));
            let latest_activity = record.and_then(|r| r.latest(&settings.activity));
            Piece {
                repository: input.repository.into(),
                worktree: input.worktree.into(),
                title: input.title.into(),
                needs_owner: titles.iter().filter(|(title, _)| *title == input.title).count() > 1,
                is_current: input.is_current,
                is_open: input.is_open,
                state: state.cloned(),
                is_unseen: !input.is_open && latest_activity.is_some_and(|at| record.and_then(|r| r.last_open).is_none_or(|open| at > open)),
                latest_activity,
                phase: phase(if is_dismissed { &none } else { &reasons }, state, pull, now),
                headline: state.and_then(|s| headline(&reasons, s, pull)),
                is_dismissed,
                reasons,
            }
        })
        .collect()
}

fn all_reasons(state: &State, pull: Option<&Pull>) -> BTreeSet<Reason> {
    let (ahead, behind) = state.ahead_behind.unwrap_or_default();
    let is_on_branch = matches!(state.head, Some(Head::Branch(_)));
    [
        (Reason::UncommittedChanges, state.changed_files > 0),
        (Reason::CommitsToPush, ahead > 0),
        (Reason::CommitsToPull, behind > 0),
        (Reason::StoppedOperation, state.operation.is_some()),
        (Reason::PullRequestAttention, is_on_branch && matches!(pull, Some(Pull::Open(p)) if p.checks == Checks::Failing || p.changes_requested)),
        (
            Reason::MergedReadyToCleanUp,
            is_on_branch && state.changed_files == 0 && matches!(pull, Some(Pull::Merged(p)) if state.tip.as_ref() == Some(&p.head)),
        ),
        (Reason::BranchWithoutPullRequest, is_on_branch && state.ahead_behind.is_some() && matches!(pull, Some(Pull::None))),
    ]
    .into_iter()
    .filter_map(|(reason, holds)| holds.then_some(reason))
    .collect()
}

fn phase(reasons: &BTreeSet<Reason>, state: Option<&State>, pull: Option<&Pull>, now: i64) -> Phase {
    use Reason::*;
    if [StoppedOperation, PullRequestAttention, MergedReadyToCleanUp].iter().any(|r| reasons.contains(r)) {
        return Phase::NeedsYou;
    }
    if !reasons.is_empty() {
        return match state {
            Some(s) if s.changed_files > 0 && s.last_changed.is_some_and(|at| now - at < CHANGING_NOW) => Phase::ChangingNow(s.changed_files),
            _ => Phase::NeedsYou,
        };
    }
    match pull {
        Some(Pull::Open(p)) if p.checks == Checks::Pending => Phase::WaitingOnChecks(p.number),
        _ => Phase::Quiet,
    }
}

fn headline(reasons: &BTreeSet<Reason>, state: &State, pull: Option<&Pull>) -> Option<Headline> {
    let has = |reason| reasons.contains(&reason);
    let (ahead, behind) = state.ahead_behind.unwrap_or_default();
    match (state.operation, pull) {
        (Some(operation), _) if has(Reason::StoppedOperation) => Some(Headline::OperationStopped(operation, state.conflicted_files)),
        (_, Some(Pull::Open(p))) if has(Reason::PullRequestAttention) && p.checks == Checks::Failing => Some(Headline::ChecksFailing(p.clone())),
        (_, Some(Pull::Open(p))) if has(Reason::PullRequestAttention) => Some(Headline::ChangesRequested(p.clone())),
        _ if has(Reason::UncommittedChanges) => Some(Headline::FilesChanged(state.changed_files)),
        _ if has(Reason::CommitsToPush) => Some(Headline::CommitsToPush(ahead)),
        (_, Some(Pull::Merged(p))) if has(Reason::MergedReadyToCleanUp) => Some(Headline::Merged(p.clone())),
        _ if has(Reason::CommitsToPull) => Some(Headline::CommitsToPull(behind)),
        _ if has(Reason::BranchWithoutPullRequest) => Some(Headline::PushedWithoutPullRequest),
        _ => None,
    }
}

/// A repository with nothing to do and nothing happening.
#[derive(Clone, Debug, PartialEq)]
pub struct QuietRepository {
    pub repository: String,
    pub title: String,
    pub head: Option<Head>,
    pub last_changed: Option<i64>,
    pub is_dismissed: bool,
}

/// What Home shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub needs_you: Vec<Piece>,
    pub in_progress: Vec<Piece>,
    pub quiet: Vec<QuietRepository>,
    /// The worktrees Push All pushes.
    pub push_all: Vec<String>,
    /// How many repositories have a worktree whose status hasn't loaded.
    pub checking: usize,
}

pub fn board(work: &[Piece], pinned: &[String]) -> Board {
    let in_rank = |rank: u8| {
        let mut pieces: Vec<Piece> = work.iter().filter(|p| p.phase.rank() == rank).cloned().collect();
        sort(&mut pieces, pinned, false);
        pieces
    };
    let checking: HashSet<&str> = work.iter().filter(|p| p.state.is_none()).map(|p| p.repository.as_str()).collect();
    Board {
        needs_you: in_rank(0),
        in_progress: in_rank(1),
        // One whose status hasn't loaded would show as quiet, then jump.
        quiet: quiet(work).into_iter().filter(|q| !checking.contains(q.repository.as_str())).collect(),
        push_all: work
            .iter()
            .filter(|p| p.state.as_ref().and_then(|s| s.ahead_behind).is_some_and(|(ahead, behind)| ahead > 0 && behind == 0))
            .map(|p| p.worktree.clone())
            .collect(),
        checking: checking.len(),
    }
}

/// The shelf's tabs: the work that needs the user or is in progress, and
/// the open worktree; and how many repositories are quiet.
pub fn shelf(work: &[Piece], pinned: &[String], arrangement: Arrangement) -> (Vec<Piece>, usize) {
    let mut pieces: Vec<Piece> = work.iter().filter(|p| p.phase != Phase::Quiet || p.is_open).cloned().collect();
    sort(&mut pieces, pinned, arrangement == Arrangement::NeedsYou);
    (pieces, quiet(work).len())
}

/// The pinned repositories' first, in pin order; then by phase, when asked;
/// then the latest minute of activity, and by title within one.
fn sort(pieces: &mut [Piece], pinned: &[String], by_phase: bool) {
    let pin = |p: &Piece| pinned.iter().position(|id| *id == p.repository).unwrap_or(usize::MAX);
    pieces.sort_by_cached_key(|p| {
        let minute = p.latest_activity.map(|at| at.div_euclid(60));
        (pin(p), if by_phase { p.phase.rank() } else { 0 }, std::cmp::Reverse(minute), p.title.to_lowercase())
    });
}

fn quiet(work: &[Piece]) -> Vec<QuietRepository> {
    let busy: HashSet<&str> = work.iter().filter(|p| p.phase != Phase::Quiet).map(|p| p.repository.as_str()).collect();
    let mut found: Vec<QuietRepository> = Vec::new();
    for piece in work.iter().filter(|p| !busy.contains(p.repository.as_str())) {
        let ix = found.iter().position(|q| q.repository == piece.repository).unwrap_or_else(|| {
            found.push(QuietRepository {
                repository: piece.repository.clone(),
                title: piece.title.clone(),
                head: None,
                last_changed: None,
                is_dismissed: false,
            });
            found.len() - 1
        });
        let quiet = &mut found[ix];
        let state = piece.state.as_ref();
        if piece.is_current {
            quiet.head = state.and_then(|s| s.head.clone());
        }
        quiet.last_changed = quiet.last_changed.max(state.and_then(|s| s.last_changed));
        quiet.is_dismissed |= piece.is_dismissed;
    }
    found.sort_by_cached_key(|q| q.title.to_lowercase());
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000;

    fn on(branch: &str) -> State {
        State { head: Some(Head::Branch(branch.into())), tip: Some("tip".into()), ahead_behind: Some((0, 0)), ..State::default() }
    }

    fn record(state: State) -> Record {
        Record { state: Some(state), ..Record::default() }
    }

    fn open_pull(checks: Checks, changes_requested: bool) -> Pull {
        Pull::Open(OpenPull { number: 7, title: "Title".into(), checks, changes_requested, updated: 0 })
    }

    fn merged_at(head: &str) -> Pull {
        Pull::Merged(MergedPull { number: 8, head: head.into(), base: "main".into(), merged: None })
    }

    fn everything() -> WorkSettings {
        use Reason::*;
        WorkSettings {
            reasons: [UncommittedChanges, CommitsToPush, StoppedOperation, PullRequestAttention, MergedReadyToCleanUp, CommitsToPull, BranchWithoutPullRequest].into(),
            ..WorkSettings::default()
        }
    }

    fn input<'a>(repository: &'a str, record: &'a Record) -> Input<'a> {
        Input { repository, worktree: repository, title: repository, is_current: true, is_open: false, record: Some(record) }
    }

    fn piece(record: &Record, settings: &WorkSettings) -> Piece {
        pieces_of_work(&[input("a", record)], settings, NOW).remove(0)
    }

    #[test]
    fn a_reason_counts_only_while_its_setting_is_on() {
        let stopped = State { operation: Some(Operation::Rebase), ..on("x") };
        let cases = [
            (Reason::UncommittedChanges, State { changed_files: 1, ..on("x") }, None),
            (Reason::CommitsToPush, State { ahead_behind: Some((1, 0)), ..on("x") }, None),
            (Reason::CommitsToPull, State { ahead_behind: Some((0, 1)), ..on("x") }, None),
            (Reason::StoppedOperation, stopped, None),
            (Reason::PullRequestAttention, on("x"), Some(open_pull(Checks::Failing, false))),
            (Reason::PullRequestAttention, on("x"), Some(open_pull(Checks::Passing, true))),
            (Reason::MergedReadyToCleanUp, on("x"), Some(merged_at("tip"))),
            (Reason::BranchWithoutPullRequest, on("x"), Some(Pull::None)),
        ];
        for (reason, state, pull) in cases {
            let record = Record { pull, ..record(state) };
            assert_eq!(piece(&record, &everything()).reasons, [reason].into(), "{reason:?}");
            let mut without = everything();
            without.reasons.remove(&reason);
            let piece = piece(&record, &without);
            assert!(piece.reasons.is_empty() && piece.headline.is_none(), "{reason:?}");
        }
    }

    #[test]
    fn a_merged_branch_is_ready_only_at_its_merged_commit_with_nothing_changed() {
        let settings = WorkSettings::default();
        let with = |state: State, pull| piece(&Record { pull: Some(pull), ..record(state) }, &settings).reasons.contains(&Reason::MergedReadyToCleanUp);
        assert!(with(on("x"), merged_at("tip")));
        assert!(!with(on("x"), merged_at("other")));
        assert!(!with(State { changed_files: 1, ..on("x") }, merged_at("tip")));
        assert!(!with(State { head: Some(Head::Detached("tip".into())), ..on("x") }, merged_at("tip")));
    }

    #[test]
    fn work_changed_lately_is_in_progress_until_its_time_runs_out() {
        let settings = WorkSettings::default();
        let changed = |ago: i64| State { changed_files: 3, last_changed: Some(NOW - ago), ..on("x") };
        assert_eq!(piece(&record(changed(CHANGING_NOW - 1)), &settings).phase, Phase::ChangingNow(3));
        assert_eq!(piece(&record(changed(CHANGING_NOW)), &settings).phase, Phase::NeedsYou);
        // A stopped operation, and committed work, need the user at once.
        assert_eq!(piece(&record(State { operation: Some(Operation::Merge), ..changed(1) }), &settings).phase, Phase::NeedsYou);
        assert_eq!(piece(&record(State { ahead_behind: Some((1, 0)), last_changed: Some(NOW), ..on("x") }), &settings).phase, Phase::NeedsYou);
        let waiting = Record { pull: Some(open_pull(Checks::Pending, false)), ..record(on("x")) };
        assert_eq!(piece(&waiting, &settings).phase, Phase::WaitingOnChecks(7));
        assert_eq!(piece(&record(on("x")), &settings).phase, Phase::Quiet);
    }

    #[test]
    fn dismissed_work_is_quiet_until_it_has_another_reason_or_changes() {
        let settings = WorkSettings::default();
        let mut dismissed = record(State { changed_files: 1, ..on("x") });
        dismissed.dismissed = [Reason::UncommittedChanges].into();
        let quiet = piece(&dismissed, &settings);
        assert!(quiet.is_dismissed && quiet.phase == Phase::Quiet && quiet.headline == Some(Headline::FilesChanged(1)));

        let mut more = dismissed.clone();
        more.state.as_mut().unwrap().ahead_behind = Some((1, 0));
        assert_eq!(piece(&more, &settings).phase, Phase::NeedsYou);

        // Commits arriving upstream leave it dismissed; its files changing
        // don't.
        let mut arrived = dismissed.clone();
        arrived.record(State { ahead_behind: Some((0, 2)), ..dismissed.state.clone().unwrap() }, false, NOW);
        assert!(!arrived.dismissed.is_empty());
        let mut touched = dismissed.clone();
        touched.record(State { fingerprint: "new".into(), ..dismissed.state.clone().unwrap() }, false, NOW);
        assert!(touched.dismissed.is_empty());
    }

    #[test]
    fn the_first_reason_is_the_headline() {
        let state = State { operation: Some(Operation::Merge), conflicted_files: 2, changed_files: 3, ahead_behind: Some((1, 4)), ..on("x") };
        let failing = Record { pull: Some(open_pull(Checks::Failing, true)), ..record(state.clone()) };
        let mut settings = everything();
        let mut said = Vec::new();
        for reason in [Reason::StoppedOperation, Reason::PullRequestAttention, Reason::UncommittedChanges, Reason::CommitsToPush, Reason::CommitsToPull] {
            said.push(piece(&failing, &settings).headline.unwrap());
            settings.reasons.remove(&reason);
        }
        assert!(matches!(
            said[..],
            [
                Headline::OperationStopped(Operation::Merge, 2),
                Headline::ChecksFailing(_),
                Headline::FilesChanged(3),
                Headline::CommitsToPush(1),
                Headline::CommitsToPull(4)
            ]
        ));
        let merged = Record { pull: Some(merged_at("tip")), ..record(State { ahead_behind: Some((0, 1)), ..on("x") }) };
        assert!(matches!(piece(&merged, &everything()).headline, Some(Headline::Merged(_))));
    }

    #[test]
    fn a_status_tells_what_happened_since_the_last_one() {
        let before = State { upstream: Some("origin/x".into()), fingerprint: "1".into(), ..on("x") };
        let since = |after: State| after.activity_since(&before);
        assert!(since(before.clone()).is_empty());
        assert_eq!(since(State { fingerprint: String::new(), tip: Some("new".into()), ..before.clone() }), [Activity::Files, Activity::Head].into());
        assert_eq!(since(State { ahead_behind: Some((0, 1)), ..before.clone() }), [Activity::Server].into());
        // Another upstream, or its first, isn't commits arriving.
        assert!(since(State { ahead_behind: Some((0, 1)), upstream: Some("origin/y".into()), ..before.clone() }).is_empty());
        assert!(before.activity_since(&State { ahead_behind: None, ..before.clone() }).is_empty());
    }

    #[test]
    fn activity_is_unseen_until_the_worktree_opens() {
        let settings = WorkSettings::default();
        let mut work = Record::default();
        work.record(on("x"), false, 10);
        assert!(!piece(&work, &settings).is_unseen);
        let next = |tip: &str| State { tip: Some(tip.into()), ..on("x") };
        work.record(next("b"), false, 20);
        assert!(piece(&work, &settings).is_unseen);
        let open = pieces_of_work(&[Input { is_open: true, ..input("a", &work) }], &settings, NOW);
        assert!(!open[0].is_unseen);
        work.opened(30);
        assert!(!piece(&work, &settings).is_unseen);
        // While it's open, what happens in it is seen.
        work.record(next("c"), true, 40);
        assert!(!piece(&work, &settings).is_unseen);
        // A kind that doesn't count is kept, and counts once it's turned on.
        work.happened(&[Activity::PullRequest].into(), false, 50);
        assert!(!piece(&work, &settings).is_unseen);
        let mut with_pulls = settings.clone();
        with_pulls.activity.insert(Activity::PullRequest);
        assert!(piece(&work, &with_pulls).is_unseen);
    }

    #[test]
    fn a_shared_linked_worktree_is_one_piece_of_work() {
        let clean = record(on("x"));
        let linked = |repository, worktree| Input { is_current: false, worktree, ..input(repository, &clean) };
        let work = pieces_of_work(
            &[input("a", &clean), linked("a", "shared"), linked("a", "b"), input("b", &clean), linked("b", "shared")],
            &WorkSettings::default(),
            NOW,
        );
        let ids: Vec<_> = work.iter().map(|p| (p.repository.as_str(), p.worktree.as_str())).collect();
        assert_eq!(ids, [("a", "a"), ("a", "shared"), ("b", "b")]);
    }

    fn changed_at(minute: Option<i64>) -> Record {
        Record { activity: minute.map(|m| (Activity::Files, m * 60)).into_iter().collect(), ..record(State { changed_files: 1, ..on("x") }) }
    }

    #[test]
    fn pinned_work_comes_first_then_the_latest_minute_then_by_title() {
        let records = [("d", changed_at(None)), ("b", changed_at(Some(5))), ("A", changed_at(Some(5))), ("c", changed_at(Some(9))), ("e", changed_at(None))];
        let inputs: Vec<Input> = records.iter().map(|(id, record)| input(id, record)).collect();
        let work = pieces_of_work(&inputs, &WorkSettings::default(), NOW);
        let order = |pinned: &[&str]| {
            let pinned: Vec<String> = pinned.iter().map(|p| p.to_string()).collect();
            board(&work, &pinned).needs_you.iter().map(|p| p.repository.clone()).collect::<String>()
        };
        assert_eq!(order(&[]), "cAbde");
        assert_eq!(order(&["e", "b"]), "ebcAd");
    }

    #[test]
    fn the_board_and_the_shelf_split_the_work() {
        let (busy, clean, unknown) = (record(State { ahead_behind: Some((2, 0)), ..on("x") }), record(on("main")), Record::default());
        let diverged = record(State { ahead_behind: Some((2, 1)), ..on("x") });
        let waiting = Record { pull: Some(open_pull(Checks::Pending, false)), ..changed_at(Some(1)) };
        let mut waiting = waiting;
        waiting.state.as_mut().unwrap().changed_files = 0;
        let work = pieces_of_work(
            &[
                input("waiting", &waiting),
                input("busy", &busy),
                Input { is_current: false, worktree: "busy-linked", ..input("busy", &clean) },
                Input { is_open: true, ..input("clean", &clean) },
                input("checking", &unknown),
                input("diverged", &diverged),
            ],
            &WorkSettings::default(),
            NOW,
        );
        let board = board(&work, &[]);
        assert_eq!(board.push_all, ["busy"]);
        assert_eq!(board.checking, 1);
        assert_eq!(board.quiet.iter().map(|q| q.title.as_str()).collect::<Vec<_>>(), ["clean"]);
        let titles = |arrangement| shelf(&work, &[], arrangement).0.iter().map(|p| p.title.clone()).collect::<Vec<_>>();
        // The latest activity first; or what needs the user, then what's in
        // progress, then the open one though it's quiet.
        assert_eq!(titles(Arrangement::RecentActivity), ["waiting", "busy", "clean", "diverged"]);
        assert_eq!(titles(Arrangement::NeedsYou), ["busy", "diverged", "waiting", "clean"]);
    }
}
