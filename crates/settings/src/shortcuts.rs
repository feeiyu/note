//! Command defaults belong to their action owners; settings store only overrides.
use gpui::{Action, App, Global, KeyBinding, KeyBindingMetaIndex, Keystroke};
use serde::{Deserialize, Deserializer};
use std::collections::BTreeMap;

/// Missing entry = defaults; null = disabled; string = replacement sequence.
pub type Overrides = BTreeMap<String, Option<String>>;
pub const MAX_STROKES: usize = 4;
// Tag bindings we can replace without disturbing bindings from other owners.
// GPUI also uses the tag when resolving NoAction: existing guards outrank it.
const MANAGED: KeyBindingMetaIndex = KeyBindingMetaIndex(u32::MAX);

pub struct Shortcut {
    /// Stable settings key, also used as the translation key for the label.
    pub id: &'static str,
    pub context: Option<&'static str>,
    defaults: &'static [&'static str],
    action: Box<dyn Action>,
}

impl Shortcut {
    pub fn new(
        id: &'static str,
        action: impl Action,
        context: Option<&'static str>,
        defaults: &'static [&'static str],
    ) -> Self {
        Self {
            id,
            context,
            defaults,
            action: Box::new(action),
        }
    }

    pub fn effective_keys<'a>(&self, overrides: &'a Overrides) -> impl Iterator<Item = &'a str> {
        let (defaults, custom) = match overrides.get(self.id) {
            None => (self.defaults, None),
            Some(custom) => (&[][..], custom.as_deref()),
        };
        defaults.iter().copied().chain(custom)
    }

    /// The effective sequences worth showing on this platform. Defaults pair
    /// `ctrl-` with `cmd-`; only the variant native to this platform is listed.
    pub fn visible_keys<'a>(&self, overrides: &'a Overrides) -> Vec<&'a str> {
        let keys = self.effective_keys(overrides).collect::<Vec<_>>();
        let (foreign, native) = if cfg!(target_os = "macos") {
            ("ctrl-", "cmd-")
        } else {
            ("cmd-", "ctrl-")
        };
        keys.iter()
            .copied()
            .filter(|key| {
                !key.contains(foreign) || !keys.contains(&key.replace(foreign, native).as_str())
            })
            .collect()
    }

    fn binding(&self, keys: &str, cx: &App) -> KeyBinding {
        load_binding(keys, self.action.boxed_clone(), self.context, cx).with_meta(MANAGED)
    }
}

/// Load a validated, user-configurable sequence with the active platform's key conventions.
pub fn load_binding(
    keys: &str,
    action: Box<dyn Action>,
    context: Option<&str>,
    cx: &App,
) -> KeyBinding {
    let predicate = context.map(|context| {
        gpui::KeyBindingContextPredicate::parse(context)
            .unwrap()
            .into()
    });
    KeyBinding::load(keys, action, predicate, false, None, cx).expect("validated shortcut")
}

#[derive(Default)]
struct Registry {
    commands: BTreeMap<&'static str, Shortcut>,
    installed: Overrides,
}

impl Global for Registry {}

pub fn register(cx: &mut App, commands: impl IntoIterator<Item = Shortcut>) {
    if !cx.has_global::<Registry>() {
        cx.set_global(Registry::default());
    }
    let mut changed = false;
    for command in commands {
        let registry = cx.global_mut::<Registry>();
        if let std::collections::btree_map::Entry::Vacant(entry) =
            registry.commands.entry(command.id)
        {
            entry.insert(command);
            changed = true;
        }
    }
    if changed {
        rebuild(cx);
    }
}

pub(super) fn sync(cx: &mut App) {
    if cx
        .try_global::<Registry>()
        .is_some_and(|registry| registry.installed != super::get(cx).key_bindings)
    {
        rebuild(cx);
    }
}

fn rebuild(cx: &mut App) {
    let overrides = &super::get(cx).key_bindings;
    let registry = cx.global::<Registry>();
    let mut bindings = Vec::new();
    // Defaults first, then user overrides. GPUI still decides by context depth
    // before declaration order, and owns chord matching and replay.
    for customized in [false, true] {
        for command in registry
            .commands
            .values()
            .filter(|c| overrides.contains_key(c.id) == customized)
        {
            bindings.extend(
                command
                    .effective_keys(overrides)
                    .map(|keys| command.binding(keys, cx)),
            );
        }
    }
    cx.global_mut::<Registry>().installed = overrides.clone();
    replace_bindings(
        cx,
        |binding| binding.meta() == Some(MANAGED),
        bindings,
        BindingPlacement::AfterExisting,
    );
}

pub enum BindingPlacement {
    BeforeExisting,
    AfterExisting,
}

/// Replace the owner's bindings without changing the order of unrelated ones.
pub fn replace_bindings(
    cx: &mut App,
    owns: impl Fn(&KeyBinding) -> bool,
    replacements: impl IntoIterator<Item = KeyBinding>,
    placement: BindingPlacement,
) {
    let keymap = cx.key_bindings();
    let map = keymap.borrow();
    let retained = map.bindings().filter(|binding| !owns(binding)).cloned();
    let bindings: Vec<_> = match placement {
        BindingPlacement::BeforeExisting => replacements.into_iter().chain(retained).collect(),
        BindingPlacement::AfterExisting => retained.chain(replacements).collect(),
    };
    drop(map);
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
}

pub fn commands(cx: &App) -> impl Iterator<Item = &Shortcut> {
    cx.try_global::<Registry>()
        .into_iter()
        .flat_map(|r| r.commands.values())
}

/// A single primary shortcut for menus. Prefer Command on macOS when the
/// default has both Command and Control variants.
pub fn primary<'a>(id: &str, cx: &'a App) -> Option<&'a str> {
    let command = cx.try_global::<Registry>()?.commands.get(id)?;
    let keys = command.visible_keys(&super::get(cx).key_bindings);
    keys.first().copied()
}

pub fn hint(id: &str, cx: &App) -> Option<String> {
    primary(id, cx).map(display)
}

/// A saved sequence as shown to people: `ctrl-shift-k down` becomes
/// `Ctrl-Shift-K Down`.
pub fn display(sequence: &str) -> String {
    sequence
        .split_whitespace()
        .map(display_stroke)
        .collect::<Vec<_>>()
        .join(" ")
}

fn display_stroke(stroke: &str) -> String {
    const MODIFIERS: [(&str, &str); 6] = [
        ("ctrl-", "Ctrl"),
        ("alt-", "Alt"),
        ("shift-", "Shift"),
        ("fn-", "Fn"),
        (
            "secondary-",
            if cfg!(target_os = "macos") {
                "Cmd"
            } else {
                "Ctrl"
            },
        ),
        (
            "cmd-",
            if cfg!(target_os = "macos") {
                "Cmd"
            } else {
                "Super"
            },
        ),
    ];
    let mut rest = stroke;
    let mut parts = Vec::new();
    // `ctrl--` binds the minus key, so a lone trailing key is never a modifier.
    'outer: while rest.len() > 1 {
        for (prefix, name) in MODIFIERS {
            if let Some(tail) = rest.strip_prefix(prefix).filter(|tail| !tail.is_empty()) {
                parts.push(name.to_owned());
                rest = tail;
                continue 'outer;
            }
        }
        break;
    }
    parts.push(match rest {
        "escape" => "Esc".to_owned(),
        "pageup" => "PageUp".to_owned(),
        "pagedown" => "PageDown".to_owned(),
        key => {
            let mut chars = key.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    });
    parts.join("-")
}

/// A command or keymap binding that shares keys or a prefix with a candidate.
/// The context travels with the name because keys only fire where they match.
#[derive(Debug, PartialEq, Eq)]
pub struct Conflict {
    pub name: String,
    /// Predicate the other binding is scoped to; `None` means everywhere.
    pub context: Option<String>,
}

/// Report shared sequences and prefixes rather than claiming which action wins:
/// context predicates are evaluated against the actual focused element.
pub fn conflicts(id: &str, sequence: &str, cx: &App) -> Vec<Conflict> {
    let Some(command) = cx.try_global::<Registry>().and_then(|r| r.commands.get(id)) else {
        return Vec::new();
    };
    if !valid_sequence(sequence) {
        return Vec::new();
    }
    let candidate = command.binding(sequence, cx);
    let intersects = |other: &KeyBinding| {
        let a = candidate.keystrokes();
        let b = other.keystrokes();
        let len = a.len().min(b.len());
        len > 0
            && (candidate.match_keystrokes(&b[..len]).is_some()
                || other.match_keystrokes(&a[..len]).is_some())
    };
    let mut found: Vec<_> = commands(cx)
        .filter(|other| other.id != id)
        .filter(|other| {
            other
                .effective_keys(&super::get(cx).key_bindings)
                .any(|keys| intersects(&other.binding(keys, cx)))
        })
        .map(|other| Conflict {
            name: i18n::t!(other.id).to_owned(),
            context: other.context.map(str::to_owned),
        })
        .collect();
    found.extend(
        cx.key_bindings()
            .borrow()
            .bindings()
            .filter(|other| other.meta() != Some(MANAGED) && intersects(other))
            .map(|other| Conflict {
                name: other.action().name().to_owned(),
                context: other.predicate().map(|predicate| predicate.to_string()),
            }),
    );
    found.sort_by(|a, b| (&a.name, &a.context).cmp(&(&b.name, &b.context)));
    found.dedup_by(|a, b| a.name == b.name && a.context == b.context);
    found
}

// Deserialization has no App. Only check syntax here; load_binding resolves
// `secondary-` against the actual host OS when installing the binding.
pub(crate) fn parse_for_validation(key: &str) -> Result<Keystroke, gpui::InvalidKeystrokeError> {
    Keystroke::parse_with_os(key, gpui::OperatingSystem::Unknown)
}

pub fn valid_sequence(sequence: &str) -> bool {
    let mut count = 0;
    for key in sequence.split_whitespace() {
        count += 1;
        if count > MAX_STROKES || !parse_for_validation(key).is_ok_and(|key| !key.key.is_empty()) {
            return false;
        }
    }
    count > 0
}

pub(crate) fn validate(overrides: &Overrides) -> Result<(), String> {
    for (id, sequence) in overrides {
        if sequence
            .as_deref()
            .is_some_and(|sequence| !valid_sequence(sequence))
        {
            return Err(i18n::t!("shortcuts.invalid", command = id));
        }
    }
    Ok(())
}

pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Overrides, D::Error> {
    let overrides = Overrides::deserialize(deserializer)?;
    validate(&overrides).map_err(serde::de::Error::custom)?;
    Ok(overrides)
}

#[cfg(test)]
mod tests {
    use super::*;

    gpui::actions!(test_shortcuts, [First, Second, Unmanaged]);

    #[gpui::test]
    fn secondary_modifier_uses_the_host_when_loading_dynamic_bindings(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::{OperatingSystem, PlatformInfo, PlatformTarget};
        let keys = String::from("secondary-k");
        assert!(valid_sequence(&keys));
        assert!(crate::validate_vim_insert_exit(&keys).is_ok());
        for (os, expected) in [
            (OperatingSystem::Mac, "cmd-k"),
            (OperatingSystem::Linux, "ctrl-k"),
        ] {
            cx.set_platform_info(PlatformInfo {
                os,
                target: PlatformTarget::Native,
            });
            cx.update(|cx| {
                let binding = load_binding(&keys, Box::new(First), None, cx);
                assert_eq!(
                    binding.match_keystrokes(&[Keystroke::parse(expected).unwrap()]),
                    Some(false)
                );
            });
        }
    }

    #[gpui::test]
    fn uses_saved_overrides_and_preserves_unmanaged_bindings(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"key_bindings":{"shortcuts.close_settings":"f9","future.action":null}}"#,
        )
        .unwrap();
        cx.update(|cx| {
            theme::init(cx);
            crate::init_at(path.clone(), cx);
            cx.bind_keys([KeyBinding::new("ctrl-k", Unmanaged, Some("Workspace"))]);
            register(
                cx,
                [
                    Shortcut::new("shortcuts.close_settings", First, Some("Settings"), &["f8"]),
                    Shortcut::new(
                        "shortcuts.search_settings",
                        Second,
                        Some("Settings"),
                        &["f9 b"],
                    ),
                ],
            );
            register(
                cx,
                [Shortcut::new(
                    "shortcuts.close_settings",
                    First,
                    Some("Settings"),
                    &["f8"],
                )],
            );
            assert_eq!(
                cx.key_bindings()
                    .borrow()
                    .bindings()
                    .filter(|binding| binding.action().as_any().is::<First>())
                    .count(),
                1
            );
            assert_eq!(
                conflicts("shortcuts.close_settings", "f9", cx),
                vec![Conflict {
                    name: i18n::t!("shortcuts.search_settings").to_owned(),
                    context: Some("Settings".to_owned()),
                }]
            );
            assert_eq!(hint("shortcuts.close_settings", cx), Some("F9".into()));
            assert_eq!(display("ctrl-shift-k down"), "Ctrl-Shift-K Down");
            assert_eq!(display("ctrl-- escape"), "Ctrl-- Esc");
            assert!(cx.key_bindings().borrow().bindings().any(|binding| {
                binding.action().as_any().is::<First>()
                    && binding.match_keystrokes(&[Keystroke::parse("f9").unwrap()]) == Some(false)
            }));
            crate::update(cx, |settings| {
                settings
                    .key_bindings
                    .insert("shortcuts.close_settings".into(), None);
            });
        });
        cx.update(|cx| {
            let map = cx.key_bindings();
            let map = map.borrow();
            assert!(
                !map.bindings()
                    .any(|binding| binding.action().as_any().is::<First>())
            );
            assert!(
                map.bindings()
                    .any(|binding| binding.action().as_any().is::<Unmanaged>())
            );
            assert_eq!(crate::get(cx).key_bindings["future.action"], None);
        });
        cx.update(|cx| {
            crate::update(cx, |settings| {
                settings
                    .key_bindings
                    .insert("shortcuts.close_settings".into(), Some(" ".into()));
            });
            assert!(crate::error(cx).is_some());
            assert_eq!(
                crate::get(cx).key_bindings["shortcuts.close_settings"],
                None
            );
        });
    }

    #[test]
    fn rejects_invalid_saved_sequences() {
        for invalid in ["", " \t", "a b c d e", "ctrl-a-b"] {
            let value = serde_json::json!({"key_bindings": {"editor.bold": invalid}});
            assert!(
                serde_json::from_value::<crate::Settings>(value).is_err(),
                "{invalid}"
            );
        }
    }
}
