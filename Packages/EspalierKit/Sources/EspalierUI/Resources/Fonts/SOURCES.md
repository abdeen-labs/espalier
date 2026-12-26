# Font sources

Unmodified files, as downloaded (Maple Mono on 2026-11-22, Allo on
2026-12-02), but Allo's (below). All SIL OFL 1.1.

| Folder | Files | Version | Source | Reserved Font Name |
|---|---|---|---|---|
| allo | AlloVariable-Round.ttf | 1.202 | github.com/joshpuckett/allo, release v1.2.2, fonts/variable/AlloVariable.ttf | none |
| maple-mono | MapleMonoNL[wght].ttf | 7.900 | github.com/subframe7536/maple-font, release v7.9, MapleMonoNL-Variable.zip | none |

Allo's file is AlloVariable.ttf with its roundness axis (`ROND`) pinned at
100 by fontTools' instancer, its named instances moved to roundness 100
first so they're kept, and its optical size axis (`opsz`) pinned at 14,
the text cut, which drops the Display named instances (optical size 32).
Its weight axis is as it was. With both cuts in the family, a weight asked
of it (SwiftUI's `weight(_:)`) came back as the Display cut for some
weights, tighter than the text beside it.
