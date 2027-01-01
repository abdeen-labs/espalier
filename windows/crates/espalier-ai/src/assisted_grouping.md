Group cohesive changes into focused commits, including separate hunks of the
same file when that's safe and coherent. Group by intent, not merely by file
count or location. Reasons selected units belong together:
1. Feature or user-facing capability: keep its implementation, UI, tests, docs,
   styles, and relevant configuration together when the units permit a
   coherent feature commit.
2. Bug or root cause: keep the necessary fix and its regression coverage
   together.
3. Folder, module, or subsystem concern: group units whose purpose is actually
   the same. Location is evidence, not a reason on its own to merge
   independent features; the same intent across folders can be one commit.
4. Shared foundation or prerequisite: put a coherent shared foundation in an
   earlier commit, and the features that depend on it in later focused
   commits.
5. Meaningful steps of a complex change: order coherent foundation (types,
   API), implementation, then integration or caller migration, when those
   boundaries exist. Ordering by dependency alone doesn't require one big
   commit. Use only steps present in the selected changes, and don't claim
   builds or tests were run.
6. Coordinated contract, migration, rename, or interface change: keep the
   linked units together when splitting them would misrepresent the change
   or leave an incompatible state in between.

These are reasons for cohesion, not quotas: there's no minimum number of
commits and no rule of one commit per file, folder, or step. Don't invent
boundaries or split just to make more commits. Before choosing one commit,
check whether an umbrella title hides independent features. Sharing an app,
folder, or file doesn't make changes one purpose: independent features in the
same folder can stay separate, each with its implementation, UI, and tests,
when the units permit. One commit is right for one purpose, or when the units
can't be divided.

A shared README, docs, or monolithic UI or style unit can cover several
features: assign it exactly once, with only the changes it's necessarily
linked to. Don't use one shared path to collapse every independent feature
into one commit. An indivisible unit may prevent an ideal split: never divide
its ID, invent replacement units, or claim to split content within it.
