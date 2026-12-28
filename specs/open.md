# Still open

Related: specs/system-integration.md, specs/plugin-boundary.md, specs/plugin-distribution.md

- Extension security model: what a WASM plugin may touch (capabilities per extension point). Native plugins are settled in `specs/system-integration.md` §9: declared permissions, the signed index for plugins of the registry, trust on first use for third-party ones.
- Testing strategy for the performance targets: a generated 200k-entry fixture and a benchmark harness in CI.
- Accessibility: egui's AccessKit support is young; screen-reader support is a known weakness to state and track.
- Design, not drawn yet (issue 60): the context menus for a folder and for a multiple selection; the contents of *Open with*; the permission-denied state of a pane; the look of the preview pane's content; further colour schemes beyond Light and Dark; a customisable toolbar.
- Design, not drawn yet (issue 139): the paste-conflict dialogue between two folders; the File info card unfolded to all its fields; the search field behind *Other…* in the properties dialogue's dropdowns, and the ACL table for the lists that are not POSIX; the two fields of a *Custom* title bar colour; Dark for the properties, keyboard shortcuts and extensions dialogues, which follow the variables. Each is built from the rules of this document and asked about in the pull request where a rule had to be assumed.
- Design, not drawn yet (issue 149): the *Connection lost* card in a pane; the *Run script?* question; the Behaviour page of the settings and the *Date format* row; the List view in Dark. Each is built from the rules of this document in the same way.
- Design, not drawn yet (issue 221): the workspace tabs at their shrunken width, the dropdown button after them and its list of every tab; the drive variant of the Properties dialogue. Each is built from the rules of this document in the same way.
- Design, not drawn yet (the look after 0.6.2): Compact; the open Filter field and the dividers of the column header under the pointer; a folded section of the side panel; the Icons, List and Tree views with filled folders; the submenu *Group by*; the headings of the dialogues, which keep their capitals for now; the wrapped descriptions of the settings. Each is built from the rules of this document in the same way.
- Plugin boundary (`specs/plugin-boundary.md`): when phase 5 counts as done, which is when the promise of its §8 begins; whether the plugin SDK is published for plugins of others; and whether a WASM host comes.
- Plugin distribution: installing a `rick-plugin-<id>` package from inside a packaged Rick, through PackageKit or `pkexec`, in place of the command to copy.
- Design, not drawn yet (plugin distribution): the *Available* list and its details in the Extensions dialogue, the update count and **Update all**, *Install from URL…*, the suggestion bar, and the registry kinds in the menu of *Connect…*. Each is built from the rules of `specs/plugin-distribution.md` in the same way.
