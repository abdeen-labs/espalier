# Changelog

All notable changes to Espalier are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

At release time, `scripts/publish-release.sh` puts the section for the
version being shipped in the appcast, and Espalier's update window shows it,
so keep entries user-facing and write them for someone deciding whether to
install the update.

## [Unreleased]

<!-- Add entries here, under [Unreleased]. At release, leave this heading and
     comment in place and insert the new "## [x.y] - YYYY-MM-DD" heading just
     below, so the entries fall under it; then repoint the [Unreleased] link
     and add a compare-link at the bottom. -->

## [1.11.7] - 2027-01-01

### Changed

- Quitting Espalier now quits it, even with "Show Espalier in the menu bar" on. The menu bar item is a separate app that stays after you press ⌘Q or close the window, and keeps its card and your paired iPhones up to date. Use Quit Espalier in the menu bar to quit both.
- While Espalier is quit and only the menu bar item is running, your Mac shows no Espalier notifications, and merged branches aren't cleaned up until you open Espalier again.
- With "Open at login" and the menu bar item both on, logging in shows only the menu bar item.
- Changes and All Work list files in the same order as Git and History, so names starting with a capital letter come first.

### Fixed

- Fixed an unfinished commit message still being there after you quit and reopened Espalier with the menu bar item on.

## [1.11.6] - 2026-12-29

### Changed

- Generating a commit message sends the AI provider only the name of a file with a very large diff, such as a big SVG, and whether it was added, modified, or deleted. Assisted commits already did this.

### Fixed

- Generating a commit message no longer fails with "Diff is too large to render" when the changes are very large.

## [1.11.5] - 2026-12-29

### Changed

- Internal cleanup only: the Mac and iPhone apps now share the code that loads their fonts. Nothing looks or works differently.

## [1.11.4] - 2026-12-28

### Fixed

- Fixed clicking the menu bar item a second time reopening its card instead of closing it.

## [1.11.3] - 2026-12-28

### Changed

- The ⌘Q menu item always says "Quit Espalier" now, instead of "Close and Keep Running" while the menu bar item is on. ⌘Q itself works the same.

## [1.11.2] - 2026-12-28

### Changed

- "Show Espalier in the menu bar" now controls background running, replacing "Keep running when quitting". When enabled, closing the window or pressing ⌘Q keeps Espalier in the menu bar (use Quit Espalier in the menu bar to quit completely). When disabled, both quit the app, even if an iPhone is paired.
- On iPhone, the Live Activity is now dismissed immediately when changes stop.

### Fixed

- Fixed duplicate Live Activities appearing on iPhone. Requires the latest Espalier for iPhone.
- Fixed reopening Espalier not restoring the main window if it was closed while minimized.

## [1.11.1] - 2026-12-28

### Fixed

- Fixed the main window not saving its size and position when quitting.

## [1.11] - 2026-12-28

### Added

- Show Espalier in the menu bar: what's changing, with its branches and line counts, what needs you, and whether your iPhone is connected. Click a row to open that work. While no window is open, Espalier leaves the Dock.
- Keep Espalier running after you quit, so your iPhone stays current: ⌘Q closes the window, and Quit Espalier in the menu bar quits completely. Without the menu bar item, quit from the Dock icon once the window is closed.
- Open Espalier at login, always in the background and never with a window.

All three are off until you turn them on in Settings ▸ Advanced.

## [1.10.2] - 2026-12-28

### Fixed

- On iPhone, the Dynamic Island cut off how much is changing and your Mac's name. Both fit beside the camera now.
- On iPhone, a Live Activity could start without its line counts. It starts with them now.

## [1.10.1] - 2026-12-28

### Changed

- After 30 days without the iPhone or the Mac, a pairing ends, and what the relay kept for it is deleted.
- When a repository's changes stop, the notification on your iPhone says "No recent changes in" and its name.

### Fixed

- On iPhone, the Live Activity said only that work was changing. It shows the repositories, their branches, and their line counts now.
- On iPhone, tapping a notification could crash Espalier. It opens the work it's about now.
- On iPhone, work opened as the app came back could take 20 seconds to load its files. They load right away now.

## [1.10] - 2026-12-28

### Added

- Espalier for iPhone. Pair one in Settings ▸ iPhone, and it shows what's changing in your repositories and worktrees while you're away from your Mac, pushed or not: the files, the diffs, and the commits. It can tell you when work goes quiet or needs you, and it has a widget and a Live Activity. Files you mark as viewed there are viewed on your Mac too. Nothing on the iPhone changes a repository.
- What your Mac sends an iPhone is encrypted between the two. The relay that passes it on can't read it, and there's no account to make.
- Choose the SSH key a repository's remotes use, in Repository Settings ▸ Remotes. Git in Terminal uses it there too.
- A remote on another GitHub server than its repository's can use the account you're signed in to there. With several accounts on that server, Espalier asks which one, once, and Repository Settings ▸ Remotes changes it.

### Changed

- While an iPhone is paired, closing the window leaves Espalier running, so the iPhone stays current.
- With several accounts on one server, the repository filter finds repositories by account, and Recent shows each one's.

### Fixed

- With several accounts on one server, avatars and the private images in pull requests, reviews, and comments could load with the wrong account, or not at all. They use the repository's now.
- Renaming your GitHub account left its repositories and its commit name and email on the old name. They follow it now.
- Removing a repository, or giving it another account, left what Espalier had saved of its pull requests and issues on disk. It's deleted now.

## [1.9] - 2026-12-26

### Removed

- The Frost theme. Espalier has one theme now, and Settings ▸ Appearance still has every palette and background tint.

### Fixed

- A pull request's file list could scroll past its first or last file and jump back, and so could the one in Preview Pull Request. Both stop at their ends now.
- Over a pull request's files, large line counts cut the number of files short, as in "140 file…". The counts go under it when they don't both fit on one line.
- In the toolbar, the pull request button touched the branch button. There's space between them now.

## [1.8.4] - 2026-12-23

### Fixed

- On Home, Control-clicking a repository under Quiet did nothing unless it had dismissed work. Every repository there has a menu now, with the same commands as the rest of Home: pin or unpin it, copy its path, show it in the Finder, open its settings, remove it, and more.
- When Git failed while you were adding a repository, Espalier said the folder wasn't a repository and offered to create one there. It shows Git's error now.

## [1.8.3] - 2026-12-23

### Changed

- On Home, Quiet always shows its repositories, grouped by owner, instead of collapsing them into one line.
- Generating a commit message leaves lockfiles, such as `package-lock.json` and `Package.resolved`, out of what's sent to the AI provider, so the message is about your own changes. They're sent only when nothing else changed.
- Espalier is now under the Mozilla Public License 2.0 instead of MIT. It's still free and open source.

## [1.8.2] - 2026-12-16

### Added

- Use in other Git apps, in Settings ▸ Git ▸ Author under Each Account. With it on, Terminal, editors, and other apps commit with each repository's account too. Espalier adds one include to your global Git config for it, and takes it out when you turn the option off. It's off until you turn it on.
- Choose an account when you create a repository. With Each Account, the first commit and the license use that account's name and email.
- A repository that isn't on GitHub can have an account, on any server: the account Publish starts on and, with Each Account, the one its commits use. Repository Settings ▸ Remotes shows it, changes it, and clears it.

### Changed

- Espalier is faster, most of all in large repositories: refreshing after files change, scrolling History and selecting commits in it, the Changes list, syntax coloring, and showing, searching, and expanding long diffs.
- Open with Default App shows a file in the Finder instead when opening it would run it: an app, an executable, or a script that its default app runs.

### Fixed

- Fetching could take a long time and a lot of CPU and memory: after it, the bundled Git repacked the repository far more than it used to. It's back to the lighter maintenance, and your Git config can still choose another.
- Signing in to a GitHub account whose primary email isn't verified says so, and how to fix it, instead of "The OAuth token request failed."

## [1.8.1] - 2026-12-13

### Added

- Little Snitch shows what each of Espalier's connections is for, and what stops working if you deny it.

### Fixed

- Clicking into the commit summary moved its text: down a little in Default, and left a little when the summary was wider than the box. It stays where it is now.
- In Default, the highlight on the first button under the commit message ran past the commit box's rounded corner. It follows the corner now.
- In Default, the rows at the bottom of a list could go missing for a moment as a bar under the list grew or shrank.

## [1.8] - 2026-12-06

### Added

- Commit as each account. Settings ▸ Git ▸ Author has Commit as: Git Config, as before, or Each Account. With Each Account, every GitHub account has a name and email of its own, filled in from its profile until you edit them, and a repository commits with its account's. Your Git config stays as it is, for other apps and for repositories without an account.
- The commit box's author popover names the account a repository commits as, and Update Email there changes that account's address.
- Repositories… on each account in Settings ▸ Accounts: check the repositories on its server that use it. It opens by itself after you sign in to an account no repository uses yet.

### Changed

- In Default, Home's In Progress shows each piece of work as a small card, in the same columns as Needs You.
- Work that's changing now is marked with a pencil on Home and the shelf, in place of the turning arc.
- The Allo typeface in the Default theme is updated to version 1.2.2, with Cyrillic letters, cleaner stroke ends and tighter spacing at text sizes.

### Fixed

- The diff drew Arabic and Hebrew backward, with Arabic's letters pulled apart. Right-to-left text reads in order now, with its letters joined, and find, the selection, and clicks follow it. In Default, Arabic in code is set in the system's rounded Arabic face, to match Maple Mono.
- On Home, the checked-out branch's pill changed color a moment after its repository loaded. A branch keeps the color of its name now.
- Fetching, pulling, or pushing from one of a repository's other worktrees signs in with the repository's account.

## [1.7.6] - 2026-11-28

### Added

- Dismiss work on Home with the × on its card. It leaves Needs You until its files, its branch, or its pull request change, and waits in Quiet, marked Dismissed. Control-click it there and choose Show in Needs You to bring it back.

### Changed

- Work moves from In Progress to Needs You as soon as its changes are committed, when something is left to do, such as commits to push. It no longer waits 10 minutes after the commit.
- In Frost, the toolbar's search field, Home's jump field, and the sidebar filter match the controls beside them, Cancel stands apart from the other buttons in a dialog, and the orange and pink branch colors no longer look like the red of Delete.

### Fixed

- Espalier could crash at launch when it watched many repositories.
- In Frost, History's dates were cut short, as "Nov…". They show whole now, and Commit Info shows a name above its address instead of cutting both.

## [1.7.5] - 2026-11-28

### Added

- Control-P and Control-N move up and down any list, as the arrow keys do, and through a filter's results while you type in it. Text you're writing keeps the keys.

### Changed

- Push After Committing is off until you turn it on in a repository. A repository where you've set it keeps your choice.
- All Work is something you open now. Changes always opens on your uncommitted changes, without the All Work | Uncommitted switch, and Branch ▸ Show All Work (⌥⌘A) shows everything on the branch, as Home's "files changed" step does. Done in its header, or ⌥⌘A again, goes back, and so does leaving Changes.
- All Work is for reading only: the commit box and the Stashed Changes row show with your uncommitted changes, not in All Work.

### Fixed

- Checking out a local branch whose name starts with a dash, such as --force, passed the name to git as an option instead of switching to the branch, and --force discarded uncommitted changes. Espalier switches to the branch now.

## [1.7.4] - 2026-11-27

### Changed

- Home no longer acts on the repository you last had open. The sidebar is dimmed there, with no count and nothing selected, and a repository's menu commands and shortcuts, such as ⌘1, ⌘2, and Push, are off until you open one. The jump field lists every repository and no branches.

### Fixed

- With the sidebar as icons, opening a repository from Home moved the icons down, out from under the pointer. They stay where they are now, with the shelf beside them.

## [1.7.3] - 2026-11-26

### Fixed

- In the Default theme, bold and semibold text was drawn in a tighter cut of the font than the text beside it, most visibly on the selected row in Settings. Every weight is the same cut now.
- Pull on a Home card opened the repository and said it had no remotes. It waits for the repository to load, then pulls.

## [1.7.2] - 2026-11-26

### Changed

- Home and the shelf show every repository as soon as Espalier opens, as it was when you last used it, and bring each one up to date as it's checked. They no longer fill in over a few seconds. The first launch after updating still fills in, once.

## [1.7.1] - 2026-11-25

### Changed

- On Home, Quiet opens into a card for each owner, with that owner's repositories listed inside. A repository that isn't on GitHub is listed under its folder. Each row says when the repository last changed, shows its branch when it isn't on the default one, and opens the repository when you click it.
- Watched folders are searched all the way down instead of three levels, and inside repositories too, so a repository kept in another one's folder is found. Folders that hold dependencies, such as node_modules, DerivedData, and Pods, are skipped.
- Fetching is faster: each remote takes one connection instead of two, and Fetch All fetches six repositories at a time instead of three.

## [1.7] - 2026-11-25

### Added

- Home, the screen Espalier now opens to. It shows what needs you across every repository and worktree as cards: changed files, commits to push, a rebase or merge that stopped, failing checks, a review that asked for changes, or a merged branch to clean up. Each card has a button for its next step, and Return takes the focused card's. The toolbar's Home button and Go ▸ Home (⌃⌘H) bring you back to it. To open on your last repository instead, turn off Open to Home in Settings ▸ Home.
- On Home, work that's still changing or waiting on its pull request's checks is listed under In Progress, and moves to Needs You once it has been quiet for 10 minutes. Repositories with nothing to do are counted under Quiet.
- The shelf: a strip of tabs under the toolbar with every worktree that has work in it, so you can see it and switch to it from inside any repository.
- Fetch All and Push All on Home. Push All asks first, listing each branch, and both say afterward what was skipped or failed.
- Clean Up, for a branch whose pull request was merged: after asking, it removes the branch's worktree and deletes the local branch.
- All Work in Changes: when a branch has commits ahead of its base, review everything on it together, commits and uncommitted changes, and mark files as viewed as you go (⌥⌘V). A mark clears when the file changes again.
- Watched folders: choose a folder with File ▸ Watch Folder…, and Espalier adds every repository in it and new ones as they appear. A new install offers it first.
- Settings ▸ Home: whether windows open to Home, the folders you watch, how the shelf is arranged, and what counts as needing you.

### Changed

- The commit button reads "Commit and Push" while Push After Committing is on, with a line under it saying what it will do. Push After Committing is now on until you turn it off in a repository.
- The counts in the repository list update a moment after files change in any repository, not only the open one.
- The toolbar's sidebar button is drawn in Espalier's own style.

## [1.6] - 2026-11-24

### Added

- A new Default theme, playful and creamy: cream cards floating on an oat background, round type, soft buttons that press down, branch and tag names on rounded pills, and a butter-yellow highlight for what's selected.
- Two palettes: Blueberry, made for the new Default, and White, which draws the main button in white.
- In Default, the highlight follows your background tint: blue on Cool, green on Sage, pink on Rose, and purple on Lavender.

### Changed

- Espalier has a new icon: a peach with its stem and leaf, on cream. Welcome, About, and the disk image show it too.
- The theme that was Default is named Frost again, and Islands is gone. Pick your theme in Settings ▸ Appearance.
- Fonts come with the theme: Default is set in Allo with Maple Mono for code, and Frost in Geist with Geist Mono. Settings ▸ Appearance no longer has font pop-ups.
- The Changes list's header reads "3 files changed", with a pill under it that says how many are in the commit, such as "All in the commit".
- The commit message's fields ask "What did you change?" and "Add more detail (optional)".
- Screens with nothing to show, such as a missing repository or a clone on its way, show their symbol on a soft tile with two fainter tiles tilted behind it.

## [1.5.6] - 2026-11-21

### Changed

- Push After Committing works for every commit, not only ones made with AI. It's in Commit Options, under Amend Last Commit, and each repository has its own setting. Nothing is pushed after amending.
- With more than one GitHub account on the same server, the repository list groups each owner's repositories by the account they use, such as "octo-org – @joe" and "octo-org – @joe-work".
- Clone's GitHub tab shows the account pop-up only when more than one account is signed in.

## [1.5.5] - 2026-11-14

### Changed

- Islands and Pop color code in their own colors: muted in Islands, bright in Pop. In Frost, operators and punctuation are gray.
- A branch no longer takes a color close to the current branch's. With the Volt palette no other branch is green, and with Iris none is blue or violet.
- In Islands and Pop, the default branch is teal or cyan beside a green accent, so it stands apart from the current branch.
- Buttons that delete or discard something are crimson beside an orange accent, such as Tangerine, so they don't look like the main button.
- Sheets and alerts have a faint outline in dark mode, so they stand out from the dimmed window behind them.

### Fixed

- In a fork, Preview Pull Request and Create Pull Request started from the fork's own default branch. They start from the parent repository's now.
- In Islands in light mode, a diff's added lines were hard to tell from its hunk headers.
- In Islands and Pop in dark mode, the selected side of a control like Simple | Graph barely stood out.

## [1.5.4] - 2026-11-14

### Changed

- Buttons that delete or discard something, like Delete in Delete Branch? and Discard Changes, are red.
- A pull request's Check Out, New Worktree…, and View on GitHub fit on one line, and a pull request you've checked out shows a green check.
- The branch list is only as tall as your branches, and a hook's output only as tall as what the hook printed.
- When changes, files, history, or a stash can't load, the message says which, in place of "Error".
- The stash's header keeps its title in a narrow column.
- In Repository Settings, the remote's address is labeled "Remote (origin)".
- In Settings, the Theme section is now Look, and the Shell section is Terminal.

### Fixed

- The sidebar's Filter field was nearly invisible in light mode.
- Open AI Settings… was cut off in the assisted commit card when no provider was set up.
- Lists in error messages, such as the reasons authentication can fail, showed as lines starting with a dash. They're bulleted now.
- A merge's commit message had an empty bar under it.
- With no changed files, the Changes header showed a checked checkbox.

## [1.5.3] - 2026-11-12

### Added

- Svelte files are syntax highlighted, with their scripts, styles, and expressions.

### Changed

- Espalier now includes Git 2.56.1.

## [1.5.2] - 2026-11-08

### Changed

- Assisted commits send the model only the name of a file that's binary or has a very large diff, and whether it was added, modified, or deleted, which saves tokens and keeps big changes from going over the model's limit. The card says so while the model plans.

### Fixed

- Assisted commits no longer fail, or get stuck on "Couldn't undo the assisted commit", when another app runs `git status` in the repository during the commit.
- When an assisted commit really can't be undone, Dismiss clears it, so you no longer have to restart Espalier. Its message no longer gets cut off.

## [1.5.1] - 2026-11-02

### Changed

- Toasts and the operation capsule are only as wide as what they hold. A toast's symbol sits in a round badge, and its close button is a small × in a soft circle.
- Text in Geist is a little heavier, so it's easier to read at the app's small sizes.
- Assisted commits write descriptions that say what a commit changes and why, rather than listing the files it touches.

### Fixed

- A repository whose remote now points at another owner, such as one moved to an organization, moves to that owner's group in the repository list.

## [1.5] - 2026-10-25

### Added

- A command palette. View ▸ Command Palette… (⌘K) lists the menu commands you can use right now, your other repositories, and the current repository's branches. Type a few letters of what you want, in any order, and press Return to run the command, switch to the repository, or check out the branch.
- Frost, a new theme: quiet, nearly colorless glass around a single card that holds your work, with lists that fade out at their edges.
- Geist, a new app font, in Settings ▸ Appearance.
- The trackpad taps lightly when a commit you're dragging in History reaches a new place to drop, or a branch in the sidebar, and when a slider reaches either end.

### Changed

- Espalier has a new icon: an E grown as an espalier, its trunk trained into three tiers with a violet fruit, in lilac in light mode and amethyst in dark.
- Espalier now uses Geist for its interface and Geist Mono for code, unless you've picked other fonts in Settings ▸ Appearance.
- Palettes aren't tied to a theme anymore: every theme takes every palette, and your palette and background stay the same when you change themes. Settings ▸ Appearance has a Theme section and a Colors section. The palettes are System, Iris, Slate, Lagoon, Plum, Tangerine, Magenta, and Volt.
- Frost replaces Orchard.
- The sync button's title, such as Push origin, and a pop-up button's choice change letter by letter instead of crossfading, and a generated commit message fades into place.

## [1.4.2] - 2026-10-25

### Changed

- The clone list groups each owner's repositories under the owner's avatar and name, as the repository list does, with a lock or fork mark after a name. The branch picker's Other Branches and Remote Branches, and Keyboard Shortcuts' menus, are headed the same way.
- A stash made outside Espalier is named by its message ("fix login"), or by the branch it was made on when it has none ("main").
- Counts in text, such as History's commit count and the diff's find count, match the text around them. Compare's list leaves out counts of zero, as the sidebar does, and an image diff's sizes read "640 × 480 · 24 KiB".
- Espalier's window appears at once when it opens, without fading in.

### Fixed

- Committing no longer flickers as the commit lands: the message clears, the button changes, and the committed files leave the list together.
- A hook that finishes quickly, such as a post-commit hook, no longer flashes its line under the commit form. A hook that runs longer shows the line, which stays long enough to read.
- Clicking Show Logs in Finder again right away no longer saves the logs a second time.

## [1.4.1] - 2026-10-24

### Changed

- The repository list is easier to scan. Each owner's repositories sit under the owner's avatar and name, the names line up in one column, and a private repository's lock is a small mark after its name. In Recent, each repository shows its owner's avatar, and a name you have in more than one place stays on one line, with its owner beside it.

## [1.4] - 2026-10-24

### Added

- Commit with AI. The commit form's Manual | Assisted switch, remembered for each repository, has the AI provider you use for commit messages split the selected changes into commits by what they do, then makes them one at a time, running your hooks. You can cancel it partway, a run that fails or is canceled takes back only the commits it made, and your files are never rewritten. Push After Committing pushes the new commits.
- Sign in to more than one GitHub account on the same server, and choose the account each repository uses in Clone, Publish, Repository Settings ▸ Remote, or the repository's Account menu. Pull requests, checks, notifications, and HTTPS pushes and pulls use that account. Repositories you already have keep the account they used.
- A conflicted file in Changes shows each conflict as its two sides, headed by their branches' names. A side's button, such as Use main's Version, keeps that side of the conflict, and Undo puts the file back.
- Espalier moves as things change: menus, sheets, the sidebar, Changes, History, and the diff ease and fade, and counts roll, instead of jumping. With Reduce Motion on, they change at once.

### Changed

- Merging and rebasing start from the branch. Merge into Current Branch…, Squash and Merge into Current Branch…, and Rebase Current Branch… pick a branch and show its Ahead commits with the method chosen, ready to start. They replace the Integrate sheet.
- A branch's header says what it's compared with ("fix/crash compared with main") and lines up with the list.
- Branches in the sidebar starts with the default branch, then your recent branches, with Other Branches and Remote Branches below. A collapsed section shows how many items it holds, and the branch picker groups branches the same way.
- During a merge, rebase, or cherry-pick, the operation panel shows Commit Merge or Continue from the start, enabled once every file is resolved, and counts the files resolved.
- A rebase names both its sides by their branches, also when it was started outside Espalier.
- Espalier now includes Git 2.56.0, Git LFS 3.8.1, and Git Credential Manager 2.9.1.

### Fixed

- Checking out a branch whose worktree's folder was deleted no longer fails: Espalier offers to remove the missing worktree and check the branch out here. The worktree list marks a missing worktree, instead of switching to a folder that isn't there.

## [1.3] - 2026-10-22

### Added

- Create pull requests in Espalier. Create Pull Request… opens a sheet with the base branch, a title, a description filled in from the repository's pull request template, and a draft option, instead of GitHub's form in the browser.
- Stop a push, pull, fetch, or publish that hangs: after 10 seconds without progress, the sync button offers Stop. A pull can be stopped only while it fetches, so nothing is left half merged or rebased.
- Undo a revert: reverting a commit selects the new commit and shows a notice with Undo, and Edit ▸ Undo Revert takes it back too.
- Menu items and buttons that can't run say why in their tooltip, and asking for one anyway, such as checking out a branch during a merge, shows the reason.
- ⌘↩ presses Commit Merge or Continue when it's enabled.

### Changed

- A link that checks out a branch or pull request in a repository you already have asks first, naming the branch, the pull request, and any remote it adds for a fork.
- Initialize Git LFS asks before replacing hooks the repository already has, and moves the old hooks to the Trash.
- A new branch can't take an existing tag's name, and a new tag can't take a branch's.
- Squash and reorder no longer offer drops below a merge, and Squash… and Reorder name the merge in the way before anything starts.
- Pull says up front that it can't run while a merge, rebase, or cherry-pick is in progress.
- Commit menu items act only where they apply: Cherry-pick…, Squash…, and Copy SHA where commits show, and Revert on the checked-out branch's commits.
- When the selected files leave Changes after a discard, commit, or Ignore, the file in their place is selected, so the list stays where it was instead of going back to the top.
- Clone and Add Worktree read a leading ~ in Local Path as your home folder, and point out a path that isn't a full path before you submit it.
- When the selected worktree's folder is removed, a notice says so and names what the window shows instead.
- Ignore File tells you when a file it ignored is still tracked, so its changes still show.
- Notices that aren't a success show a gray symbol instead of a green one.

### Fixed

- The window no longer flashes empty as Espalier opens.
- Discarding a deleted file no longer deletes an untracked folder or file now at its path.
- Discarding changes permanently removes staged new files and renamed files' new paths, instead of leaving them behind.
- Merge, rebase, push, and new branches use the branch when a tag has the same name.
- A build or tool writing into folders git ignores no longer keeps Espalier refreshing the repository.
- Very large diffs no longer load in full before showing as too large.
- Stash Changes and Continue is no longer offered on a detached HEAD, where it did nothing.
- Pull, Push, and Fetch could wait for a later full refresh before finishing.
- A token in a remote's address no longer appears in Espalier's log.
- Move to Applications handles an app name with accented characters.
- While a rebase stops on conflicts, discarding several selected files or using Edit ▸ Delete no longer discards tracked files; only untracked files can be discarded then, as in a file's menu.
- A submodule that can't be committed no longer counts toward the commit: the file count, the Commit button, and Include All leave it out.
- Cancelling Clone while it looks up the repository no longer starts the clone anyway.
- A link or command-line open that Espalier can't act on, such as a branch that doesn't exist or a pull request whose fork was deleted, says why instead of stopping silently.
- Go ▸ Back, Forward, First Parent, Second Parent, and Child work in History's simple list, not just the graph, and Back and Forward stay within the repository you're in.
- ⌘F in History focuses the commit search.
- The toolbar search clears when you switch repositories.
- Opening a file from a stash or a commit that isn't on disk beeps, instead of trying to open a missing path.
- VoiceOver no longer announces "Pull complete" for a pull that stops on conflicts.

## [1.2.1] - 2026-10-18

### Changed

- The commit message card shows a focus ring while you type in it, as the filter fields do.
- As you filter one of the sidebar icons' popovers, it grows and shrinks from the bottom, so the filter field stays where it is.

### Fixed

- A sidebar icon's popover opens in place, instead of bouncing as it appears.
- Clicking just beside a popover, such as on the sidebar icon that opened it, now closes it, instead of doing nothing.
- A popover now closes on Escape or a click outside it while one of its tooltips shows.
- A sidebar icon stays highlighted while its popover is open.
- The sidebar icons' popovers no longer scroll when everything in them fits.
- Lists, popovers, menus, sheets, and Settings no longer bounce past their ends when you scroll them.

## [1.2] - 2026-10-17

### Changed

- The repository list marks each repository with a symbol for its kind: a folder for one on GitHub, a lock for a private one, a branch for a fork, and a computer for one that isn't on GitHub. They replace the letter badges.
- Clone now warns about a folder whose name ends in .app, which macOS treats as an app, instead of refusing it.

### Fixed

- Opening a repository link or a folder in Espalier now brings it to the front, instead of leaving it behind other windows.
- Clone no longer suggests a folder it can't use for a repository whose name ends in .app: for getworkouts.app, it suggests getworkouts-app.
- A repository listed both in Recent and under its owner is now highlighted in one place at a time, and the arrow keys move through both.
- The repository list, the branch list, and sheets no longer bounce sideways when you swipe across them.

## [1.1] - 2026-10-17

### Fixed

- Answering whether Espalier should check for updates automatically no longer quits it.
- Scrolling a pane in Settings no longer draws its content over the pane's name.
- Clicking below the files in Changes now leaves no file selected, instead of selecting the first file again a moment later.
- A tooltip showing as Mission Control opens no longer stretches the window's highlight past its bottom edge.

## [1.0] - 2026-10-17

The first release.

[Unreleased]: https://github.com/abdeen-labs/espalier/compare/v1.11.7...HEAD
[1.11.7]: https://github.com/abdeen-labs/espalier/compare/v1.11.6...v1.11.7
[1.11.6]: https://github.com/abdeen-labs/espalier/compare/v1.11.5...v1.11.6
[1.11.5]: https://github.com/abdeen-labs/espalier/compare/v1.11.4...v1.11.5
[1.11.4]: https://github.com/abdeen-labs/espalier/compare/v1.11.3...v1.11.4
[1.11.3]: https://github.com/abdeen-labs/espalier/compare/v1.11.2...v1.11.3
[1.11.2]: https://github.com/abdeen-labs/espalier/compare/v1.11.1...v1.11.2
[1.11.1]: https://github.com/abdeen-labs/espalier/compare/v1.11...v1.11.1
[1.11]: https://github.com/abdeen-labs/espalier/compare/v1.10.2...v1.11
[1.10.2]: https://github.com/abdeen-labs/espalier/compare/v1.10.1...v1.10.2
[1.10.1]: https://github.com/abdeen-labs/espalier/compare/v1.10...v1.10.1
[1.10]: https://github.com/abdeen-labs/espalier/compare/v1.9...v1.10
[1.9]: https://github.com/abdeen-labs/espalier/compare/v1.8.4...v1.9
[1.8.4]: https://github.com/abdeen-labs/espalier/compare/v1.8.3...v1.8.4
[1.8.3]: https://github.com/abdeen-labs/espalier/compare/v1.8.2...v1.8.3
[1.8.2]: https://github.com/abdeen-labs/espalier/compare/v1.8.1...v1.8.2
[1.8.1]: https://github.com/abdeen-labs/espalier/compare/v1.8...v1.8.1
[1.8]: https://github.com/abdeen-labs/espalier/compare/v1.7.6...v1.8
[1.7.6]: https://github.com/abdeen-labs/espalier/compare/v1.7.5...v1.7.6
[1.7.5]: https://github.com/abdeen-labs/espalier/compare/v1.7.4...v1.7.5
[1.7.4]: https://github.com/abdeen-labs/espalier/compare/v1.7.3...v1.7.4
[1.7.3]: https://github.com/abdeen-labs/espalier/compare/v1.7.2...v1.7.3
[1.7.2]: https://github.com/abdeen-labs/espalier/compare/v1.7.1...v1.7.2
[1.7.1]: https://github.com/abdeen-labs/espalier/compare/v1.7...v1.7.1
[1.7]: https://github.com/abdeen-labs/espalier/compare/v1.6...v1.7
[1.6]: https://github.com/abdeen-labs/espalier/compare/v1.5.6...v1.6
[1.5.6]: https://github.com/abdeen-labs/espalier/compare/v1.5.5...v1.5.6
[1.5.5]: https://github.com/abdeen-labs/espalier/compare/v1.5.4...v1.5.5
[1.5.4]: https://github.com/abdeen-labs/espalier/compare/v1.5.3...v1.5.4
[1.5.3]: https://github.com/abdeen-labs/espalier/compare/v1.5.2...v1.5.3
[1.5.2]: https://github.com/abdeen-labs/espalier/compare/v1.5.1...v1.5.2
[1.5.1]: https://github.com/abdeen-labs/espalier/compare/v1.5...v1.5.1
[1.5]: https://github.com/abdeen-labs/espalier/compare/v1.4.2...v1.5
[1.4.2]: https://github.com/abdeen-labs/espalier/compare/v1.4.1...v1.4.2
[1.4.1]: https://github.com/abdeen-labs/espalier/compare/v1.4...v1.4.1
[1.4]: https://github.com/abdeen-labs/espalier/compare/v1.3...v1.4
[1.3]: https://github.com/abdeen-labs/espalier/compare/v1.2.1...v1.3
[1.2.1]: https://github.com/abdeen-labs/espalier/compare/v1.2...v1.2.1
[1.2]: https://github.com/abdeen-labs/espalier/compare/v1.1...v1.2
[1.1]: https://github.com/abdeen-labs/espalier/compare/v1.0...v1.1
[1.0]: https://github.com/abdeen-labs/espalier/tree/v1.0
