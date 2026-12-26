//! Espalier's git layer for Windows: runs the bundled git (dugite-native)
//! and parses its output. Ported from the Mac app's GitKit.

mod all_work;
mod assisted;
mod availability;
mod branch_edits;
pub mod branching;
pub mod changes;
mod config;
mod creating;
mod credentials;
mod describe;
mod expansion;
pub mod diffs;
pub mod discard;
pub mod hooks;
mod identities;
mod lfs;
mod failures;
mod forks;
mod log;
pub mod merging;
mod names;
mod pull_requests;
pub mod repository;
pub mod resolutions;
pub mod repository_settings;
mod rewriting;
mod undoing;
pub mod runner;
mod pull_request_form;
mod shared_identities;
mod stashing;
mod work;
pub mod status;
pub mod sync;
mod commit_graph;
mod proxy;
mod push_protection;
mod pushing;
mod pruning;
mod stopping;
pub mod working;
mod worktrees;

pub use describe::{describe_error, raw_output};
pub use failures::{failure, signing_failure, Failure};
pub use expansion::{split_lines, Direction, Expandable, Expanded, Expansion, EXPANSION_STEP};
pub use credentials::{Answer, Ask, Keeper, Login};
pub use hooks::{HookRun, HookState};
pub use identities::IdentitySource;
pub use shared_identities::{
    common_git_directory, remove_shared_identities, update_shared_include, write_shared_identities, SharedIdentity, ROUTING_FILE,
};
pub use pull_request_form::{branches_on_remote, pull_request_seed, PullRequestSeed};
pub use all_work::{all_work, AllWork, AllWorkComparison, AllWorkFile};
pub use assisted::{AssistedError, AssistedProgress, AssistedRun, AssistedSnapshot, AssistedTransaction, AssistedUnit, PlannedCommit, ValidPlan};
pub use config::{config_lock_file, global_config_path, global_settings, is_valid_author_name, set_global_value, signs_commits, GlobalSettings};
pub use diffs::{DiffContent, DiffSource, SubmoduleDiff};
pub use changes::{get_changed_files, get_changed_files_between, get_commit_diff, Changeset, CommittedFile, DiffLine, DiffLineKind, FileDiff};
pub use log::{get_commits, get_commits_with_file_counts, Commit, CommitIdentity};
pub use commit_graph::write_commit_graph_if_missing;
pub use merging::{clear_leftover_rebase, leftover_rebase, LeftoverRebase};
pub use merging::{
    abort_merge, abort_rebase, commit_merge, conflict_marker_count, conflicted_files, continue_rebase, git_dir, unmergeable_files, in_progress, is_conflicted,
    is_deletion_conflict, mark_resolved, merge, merge_message, parse_conflicts, rebase, resolve_block, resolve_block_in_file, resolve_with_side,
    undo_resolution, BlockChoice, ConflictBlock, InProgress, OperationResult, Side,
};
pub use resolutions::{
    apply_resolutions, commits_of_sides, deleted_side, merge_head_branch, read_conflicted, resolution_source, ConflictedText, FileChange, NotApplied,
};
pub use repository_settings::{
    add_remote, escape_ignore_pattern, ignore, read_git_ignore, remove_remote, repository_author, repository_description, save_git_ignore,
    set_remote_url, set_repository_author, Ignore, RepositoryAuthor, INVALID_AUTHOR_NAME,
};
pub use availability::{add_safe_directory, repository_type, RepositoryType};
pub use undoing::{cherry_pick_onto, commits_left_behind, continue_undoable, go_back, run_undoable, undo_operation, CherryPickTarget, OperationUndo, StartedOperation, UndoOffer, Undoable, UndoableKind};
pub use rewriting::{abort_sequencer, checkout_commit, cherry_pick, combined_message, continue_sequencer, reorder, reset_to, revert, squash};
pub use repository::{
    clone_folder_name, clone_repository, clone_url, parse_remote, parse_repository_identifier, repository_root,
    sanitized_repository_name, urls_match, validate_clone_path, CloneProgress, RemoteUrl,
};
pub use creating::{
    check_destination, existing_files, fill_repository, git_ignore_names, init_repository, licenses, new_repository_path, CreateRequest, Destination,
    ExistingFiles, License,
};
pub use runner::{ExecOptions, GitOutput, GitRuntime};
pub use status::{get_status, AppFileStatusKind, FileEntry, StatusResult, UnmergedEntrySummary, WorkingDirectoryFile};
pub use branching::{check_branch_name, check_tag_name, create_branch_at, create_branch_only, create_tag, delete_tag, create_branch, get_stashes, last_stash_for_branch, create_stash_entry, switch_branch, switch_to, ChangesStrategy, CheckoutTarget, StashEntry, SwitchOutcome};
pub use branch_edits::{
    ahead_behind, delete_branch, delete_remote_branch, mergeability, recent_branch_names, rename_branch, Mergeability,
};
pub use names::{ref_name_conflict, sanitized_ref_name, RefNameConflict};
pub use pull_requests::{branch_named, branch_upstreams, BranchUpstream, is_fork_remote_marked, prune_fork_remotes, pull_request_branch, pull_request_changes, remote_urls, PullRequestHead, RangeChanges, FORK_REMOTE_PREFIX};
pub use pruning::{branches_to_prune, prune_branch, restore_branch, PrunedBranch};
pub use push_protection::{blocked_secrets, DetectedSecret, SecretLocation};
pub use pushing::{push_all, push_remotes, set_push_destination, PushRequest, Pushed};
pub use stopping::Stop;
pub use stashing::{apply_stash, conflicted_restore, drop_stash, pop_stash, settle_restore, ConflictedRestore, Settled};
pub use sync::{pull_rebases, fast_forward_other_branches, fetch, fetch_and_fast_forward, force_push, get_remotes, is_ancestor, pull, push, remotes_to_fetch, split_upstream, SyncAction};
pub use discard::{discard_changes, discard_lines, format_patch_to_discard, undo_commit, Trash};
#[cfg(windows)]
pub use discard::RecycleBin;
pub use forks::{add_upstream_remote, check_can_fork, convert_to_fork, update_upstream_remote, UpstreamRemote};
pub use lfs::{initialize_lfs, install_lfs_filters, is_lfs_filter_mismatch, is_using_lfs, LfsAnswer, LfsHooks, LfsOutcome};
pub use work::{
    clean_up, plan_clean_up, push_target, push_worktree, snapshot_worktree, CleanUpKind, CleanUpOutcome, CleanUpPlan, CleanUpRequest, PushRefusal,
    PushTarget, WorktreeSnapshot,
};
pub use worktrees::{add_worktree, list_worktrees, remove_worktree, rename_worktree, same_folder, worktree_holding, Worktree, WorktreeBranch};
pub use working::{commit_files, create_commit, oversized_files, parse_author, split_co_authors, CommitOptions, files_diff_text, format_patch, get_line_counts, get_working_directory_diff, FileToCommit, LineSelection, SelectionKind};

/// Why a git call failed.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("the bundled git wasn't found; run windows/scripts/fetch-git.ps1")]
    GitNotFound,
    #[error("couldn't run git for {name}: {source}")]
    Spawn { name: String, source: std::io::Error },
    #[error("git {name} failed with exit code {exit_code}: {stderr}")]
    Failed { name: String, exit_code: i32, stderr: String },
    #[error("{0}")]
    Parse(String),
    /// The user stopped it.
    #[error("The operation was stopped.")]
    Stopped,
    /// The Recycle Bin refused a discarded file: `files` still have their
    /// changes.
    #[error("couldn't move the discarded changes to the Recycle Bin: {why}")]
    NotRecycled { files: Vec<WorkingDirectoryFile>, why: String },
}
