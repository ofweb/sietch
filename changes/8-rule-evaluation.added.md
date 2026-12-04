Rules are evaluated in list order and the last match wins. A rule that matches
a folder covers everything inside it, a later rule can re-include a path
inside an excluded folder, and `to_add`/`to_remove` adjust a path's plans.
