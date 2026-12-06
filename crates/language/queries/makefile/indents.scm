; Recipes require a literal Tab. Assignments and include lines are not rules.
(rule (recipe)? @indent.body) @indent.header.tab
(comment) @indent.comment
(string) @indent.ignore
