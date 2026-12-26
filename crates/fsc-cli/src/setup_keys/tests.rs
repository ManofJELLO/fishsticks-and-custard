use super::*;

fn combo(s: &str) -> Combo {
    Combo::parse(s).unwrap_or_else(|| panic!("{s} should parse"))
}

fn keys() -> Keys {
    Keys::from_config("alt+a", "alt+shift+a", "alt+s", "alt+shift+d", "alt+shift+s").unwrap()
}

/// A scratch home with the usual folders, removed when dropped.
struct Scratch {
    env: Env,
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let home = std::env::temp_dir().join(format!("fsc-setup-keys-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let env = Env {
            config: home.join(".config"),
            data: home.join(".local/share"),
            data_dirs: vec![home.join("usr/share")],
            home,
            fsc: "fsc".into(),
            fscd: "fscd".into(),
            gnome: None,
        };
        Scratch { env }
    }

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.env.home.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.env.home.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.env.home);
    }
}

/// Only the file changes: tests don't run desktop programs.
fn apply_files(changes: &[Change]) {
    let files: Vec<Change> = changes
        .iter()
        .filter_map(|c| match c {
            Change::Run { .. } => None,
            Change::Write { path, text } => Some(Change::Write { path: path.clone(), text: text.clone() }),
            Change::Edit { path, text, what } => Some(Change::Edit { path: path.clone(), text: text.clone(), what: what.clone() }),
            Change::Remove { path } => Some(Change::Remove { path: path.clone() }),
            Change::AddLine { path, line, seed } => Some(Change::AddLine { path: path.clone(), line: line.clone(), seed: seed.clone() }),
            Change::RemoveLine { path, line } => Some(Change::RemoveLine { path: path.clone(), line: line.clone() }),
            Change::RemoveCopy { path, original } => Some(Change::RemoveCopy { path: path.clone(), original: original.clone() }),
        })
        .collect();
    apply(&files).unwrap();
}

#[test]
fn combos_parse_every_way_desktops_write_them() {
    let a = combo("alt+shift+a");
    for s in ["Alt+Shift+A", "<Alt><Shift>a", "<Shift><Alt>a", "Mod1+Shift+a", "ALT + SHIFT + A", "option+shift+a", "Shift+Alt+A"] {
        assert_eq!(combo(s), a, "{s}");
    }
    assert!(combo("Mod4+Return").logo);
    assert_eq!(combo("<Primary><Alt>t"), combo("ctrl+alt+t"));
    assert_eq!(combo("super+f12").key, "f12");
    for bad in ["", "alt+", "hyper+a", "alt+XF86AudioPlay", "alt+f25", "<Alt"] {
        assert!(Combo::parse(bad).is_none(), "{bad}");
    }
}

#[test]
fn combos_written_for_each_desktop() {
    let a = combo("alt+shift+a");
    assert_eq!(a.hyprland(), "ALT + SHIFT + A");
    assert_eq!(a.sway(), "Mod1+Shift+a");
    assert_eq!(a.niri(), "Alt+Shift+A");
    assert_eq!(a.gnome(), "<Alt><Shift>a");
    assert_eq!(a.kde(), "Alt+Shift+A");
    assert_eq!(a.cosmic(), "(modifiers: [Alt, Shift], key: \"a\")");
    let s = combo("super+ctrl+space");
    assert_eq!(s.kde(), "Meta+Ctrl+Space");
    assert_eq!(s.sway(), "Mod4+Ctrl+space");
    assert_eq!(s.gnome(), "<Super><Control>space");
    assert_eq!(combo("alt+f5").gnome(), "<Alt>F5");
    // Each desktop's form reads back as the same key.
    for c in [combo("alt+a"), combo("super+shift+f3"), combo("ctrl+alt+space")] {
        for written in [c.hyprland(), c.sway(), c.niri(), c.gnome(), c.kde()] {
            assert_eq!(combo(&written), c, "{written}");
        }
        assert_eq!(cosmic_combo(&format!("{}: Spawn(\"x\")", c.cosmic())), Some(c));
    }
}

#[test]
fn keys_from_settings() {
    assert!(Keys::from_config("", "", "", "", "").is_err());
    assert!(Keys::from_config("alt+a", "alt+a", "", "", "").is_err());
    assert!(Keys::from_config("alt+a", "", "alt+a", "", "").is_err());
    assert!(Keys::from_config("alt+nonsense", "", "", "", "").is_err());
    let k = Keys::from_config("", "alt+shift+a", "", "", "").unwrap();
    assert!(k.type_key.is_none() && k.talk.is_some());
    // A letter alone would be gone from every app; an F key is fine.
    for typing in ["a", "shift+a", "space"] {
        assert!(Keys::from_config(typing, "", "", "", "").is_err(), "{typing}");
    }
    assert!(Keys::from_config("f9", "shift+f10", "", "", "").is_ok());
}

#[test]
fn desktops_by_name() {
    assert_eq!(Desktop::parse("ubuntu:GNOME"), Some(Desktop::Gnome));
    assert_eq!(Desktop::parse("KDE"), Some(Desktop::Kde));
    assert_eq!(Desktop::parse("Hyprland"), Some(Desktop::Hyprland));
    assert_eq!(Desktop::parse("COSMIC"), Some(Desktop::Cosmic));
    assert_eq!(Desktop::parse("XFCE"), None);
    assert!(Desktop::Sway.has_release() && !Desktop::Gnome.has_release());
}

#[test]
fn fsc_commands_recognised() {
    assert!(runs_fsc("hl.bind(\"SUPER + A\", hl.dsp.exec_cmd(\"fsc type\"))"));
    assert!(runs_fsc("bindsym $mod+a exec /usr/bin/fsc listen"));
    assert!(runs_fsc("Mod+A { spawn \"fsc\" \"type\"; }"));
    assert!(!runs_fsc("bindsym $mod+a exec fscd"));
    assert!(!runs_fsc("exec fsc status"));
    assert_eq!(shell_cmd("/opt/my apps/fsc", "type"), "'/opt/my apps/fsc' type");
}

#[test]
fn ron_maps_and_lists() {
    let text = "{\n    // mine\n    (modifiers: [Super], key: \"x\"): Spawn(\"echo a, b // not a comment\"),\n    (modifiers: [], key: \"F1\"): Disable,\n}\n";
    let entries = ron_entries(text, '{', '}').unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries[0].ends_with("Spawn(\"echo a, b // not a comment\")"));
    assert_eq!(ron_entries(&ron_join(&entries, '{', '}'), '{', '}').unwrap(), entries);
    assert_eq!(ron_entries("", '[', ']').unwrap(), Vec::<String>::new());
    assert_eq!(ron_entries("[]", '[', ']').unwrap(), Vec::<String>::new());
    assert!(ron_entries("{ (a: [b) }", '{', '}').is_none());
    assert!(ron_entries("[1, 2]", '{', '}').is_none());
}

#[test]
fn hyprland_binds_and_takes_them_back() {
    let s = Scratch::new("hypr");
    let own = "hl.bind(\"SUPER + Q\", hl.dsp.exec_cmd(\"kitty\"))\n";
    s.write(".config/hypr/hyprland.lua", own);
    let plan = binding(Desktop::Hyprland, &s.env, &keys()).unwrap();
    assert!(plan.clashes.is_empty(), "{:?}", plan.clashes);
    apply_files(&plan.changes);
    let ours = s.read(".config/hypr/fsc-keys.lua");
    assert!(ours.contains("hl.bind(\"ALT + A\", hl.dsp.exec_cmd(\"fsc type\"))"));
    assert!(ours.contains("hl.bind(\"ALT + SHIFT + A\", hl.dsp.exec_cmd(\"fsc release\"), { release = true })"));
    assert!(ours.contains("class = \"^(dev\\\\.fsc\\\\.FishsticksAndCustard)$\", title = \"^(Custard Fish)$\""));
    assert!(s.read(".config/hypr/hyprland.lua").contains("dofile("));
    // Again: same files, one include line.
    apply_files(&binding(Desktop::Hyprland, &s.env, &keys()).unwrap().changes);
    assert_eq!(s.read(".config/hypr/hyprland.lua").matches("dofile(").count(), 1);

    apply_files(&removal(Desktop::Hyprland, &s.env).unwrap().changes);
    assert_eq!(s.read(".config/hypr/hyprland.lua"), own);
    assert!(!s.env.config.join("hypr/fsc-keys.lua").exists());
    assert!(removal(Desktop::Hyprland, &s.env).unwrap().changes.is_empty());
}

#[test]
fn hyprland_knows_its_line_by_the_old_name() {
    let s = Scratch::new("hypr-old-name");
    let own = "hl.bind(\"SUPER + Q\", hl.dsp.exec_cmd(\"kitty\"))\n";
    let file = under(&s.env.config, "hypr/fsc-keys.lua");
    // As added up to 0.31.
    let line = format!("dofile(\"{}\") -- Fishsticks & Custard keys (fsc setup-keys)", lua_escape(&file.display().to_string()));
    s.write(".config/hypr/hyprland.lua", &format!("{own}\n{line}\n"));
    s.write(".config/hypr/fsc-keys.lua", "");
    apply_files(&binding(Desktop::Hyprland, &s.env, &keys()).unwrap().changes);
    assert_eq!(s.read(".config/hypr/hyprland.lua").matches("dofile(").count(), 1);
    apply_files(&removal(Desktop::Hyprland, &s.env).unwrap().changes);
    assert_eq!(s.read(".config/hypr/hyprland.lua"), own);
}

#[test]
fn hyprland_clashes_and_existing_fsc_binds_stop_it() {
    let s = Scratch::new("hypr-clash");
    s.write(
        ".config/hypr/hyprland.lua",
        "hl.bind(\"ALT + A\", hl.dsp.exec_cmd(\"something\"))\nhl.bind(\"SUPER + A\", hl.dsp.exec_cmd(\"fsc type\"))\n",
    );
    let plan = binding(Desktop::Hyprland, &s.env, &keys()).unwrap();
    assert_eq!(plan.clashes.len(), 2, "{:?}", plan.clashes);
    assert!(plan.clashes[0].contains("Alt+A is already used") && plan.clashes[0].contains("line 1"));
    assert!(plan.clashes[1].contains("you already bind fsc"));
}

#[test]
fn hyprland_conf_users_get_lines_to_paste() {
    let s = Scratch::new("hyprconf");
    s.write(".config/hypr/hyprland.conf", "");
    let e = binding(Desktop::Hyprland, &s.env, &keys()).err().unwrap().to_string();
    assert!(e.contains("bind = ALT, A, exec, fsc type") && e.contains("bindr = ALT SHIFT, A, exec, fsc release"), "{e}");
}

#[test]
fn sway_binds_with_release_and_resolves_mod() {
    let s = Scratch::new("sway");
    let own = "set $mod Mod1\nbindsym $mod+Return exec foot\n";
    s.write(".config/sway/config", own);
    let plan = binding(Desktop::Sway, &s.env, &keys()).unwrap();
    assert!(plan.clashes.is_empty());
    apply_files(&plan.changes);
    let ours = s.read(".config/sway/fsc-keys");
    assert!(ours.contains("bindsym Mod1+a exec fsc type\n"));
    assert!(ours.contains("bindsym --release Mod1+Shift+a exec fsc release\n"));
    assert!(ours.contains("for_window [app_id=\"^dev.fsc.FishsticksAndCustard$\" title=\"^Custard Fish$\"] floating enable, sticky enable"));
    apply_files(&removal(Desktop::Sway, &s.env).unwrap().changes);
    assert_eq!(s.read(".config/sway/config"), own);

    // $mod is Alt here, so $mod+a is Alt+A.
    s.write(".config/sway/config", "set $mod Mod1\nbindsym $mod+a focus parent\n");
    let plan = binding(Desktop::Sway, &s.env, &keys()).unwrap();
    assert_eq!(plan.clashes.len(), 1, "{:?}", plan.clashes);
}

#[test]
fn niri_binds_through_an_include() {
    let s = Scratch::new("niri");
    let own = "binds {\n    Mod+T { spawn \"alacritty\"; }\n    Alt+Shift+A { close-window; }\n}\n";
    s.write(".config/niri/config.kdl", own);
    let plan = binding(Desktop::Niri, &s.env, &keys()).unwrap();
    assert_eq!(plan.clashes.len(), 1, "{:?}", plan.clashes);
    assert!(plan.notes.iter().any(|n| n.contains("tapping")));
    apply_files(&plan.changes);
    let ours = s.read(".config/niri/fsc.kdl");
    assert!(ours.contains("Alt+A hotkey-overlay-title=\"Custard Fish: type\" { spawn \"fsc\" \"type\"; }"));
    assert!(ours.contains("match app-id=r#\"^dev\\.fsc\\.FishsticksAndCustard$\"# title=r#\"^Custard Fish$\"#"));
    assert!(s.read(".config/niri/config.kdl").ends_with("\ninclude \"fsc.kdl\"\n"));
    apply_files(&removal(Desktop::Niri, &s.env).unwrap().changes);
    assert_eq!(s.read(".config/niri/config.kdl"), own);
}

#[test]
fn niri_without_a_config_starts_from_its_default() {
    let s = Scratch::new("niri-seed");
    assert!(binding(Desktop::Niri, &s.env, &keys()).is_err());
    s.write("usr/share/doc/niri/default-config.kdl", "binds {\n    Mod+T { spawn \"alacritty\"; }\n}\n");
    apply_files(&binding(Desktop::Niri, &s.env, &keys()).unwrap().changes);
    let main = s.read(".config/niri/config.kdl");
    assert!(main.starts_with("binds {") && main.ends_with("include \"fsc.kdl\"\n"));
    assert!(main.contains("// fsc copied this file from"));
    // Autostart shares the copy; taking one out keeps it for the other.
    apply_files(&autostart_on(Desktop::Niri, &s.env).unwrap().changes);
    apply_files(&removal(Desktop::Niri, &s.env).unwrap().changes);
    assert!(s.env.config.join("niri/config.kdl").exists());
    // Both out: the copy goes.
    apply_files(&autostart_off(Desktop::Niri, &s.env).unwrap().changes);
    assert!(!s.env.config.join("niri/config.kdl").exists());
    assert!(!s.env.config.join("niri/fsc.kdl").exists());

    // A config the user had, even one identical to the default, stays.
    let default = s.read("usr/share/doc/niri/default-config.kdl");
    s.write(".config/niri/config.kdl", &default);
    apply_files(&binding(Desktop::Niri, &s.env, &keys()).unwrap().changes);
    apply_files(&removal(Desktop::Niri, &s.env).unwrap().changes);
    assert_eq!(s.read(".config/niri/config.kdl"), default);
}

#[test]
fn gnome_custom_shortcuts() {
    let mut s = Scratch::new("gnome");
    s.env.gnome = Some(GnomeState {
        list: vec![gnome_path("custom0")],
        bound: vec![
            ("org.gnome.shell.keybindings toggle-application-view".into(), "<Super>a".into()),
            (format!("custom shortcut {} ('kitty')", gnome_path("custom0")), "<Super>Return".into()),
        ],
    });
    let plan = binding(Desktop::Gnome, &s.env, &keys()).unwrap();
    assert!(plan.clashes.is_empty(), "{:?}", plan.clashes);
    let runs: Vec<String> = plan
        .changes
        .iter()
        .map(|c| match c {
            Change::Run { program, args, .. } => format!("{program} {}", args.join(" ")),
            _ => panic!("GNOME changes are gsettings runs"),
        })
        .collect();
    let entry = format!("{GNOME_ENTRY_SCHEMA}:{}", gnome_path("fsc-talk"));
    assert!(runs.contains(&format!("gsettings set {entry} binding '<Alt><Shift>a'")), "{runs:#?}");
    assert!(runs.contains(&format!("gsettings set {entry} command 'fsc listen'")));
    assert_eq!(
        runs.last().unwrap(),
        &format!(
            "gsettings set {GNOME_SCHEMA} custom-keybindings ['{}', '{}', '{}', '{}', '{}', '{}']",
            gnome_path("custom0"),
            gnome_path("fsc-type"),
            gnome_path("fsc-talk"),
            gnome_path("fsc-look"),
            gnome_path("fsc-dictate"),
            gnome_path("fsc-read")
        )
    );

    // Taken keys and fsc's own entries.
    s.env.gnome = Some(GnomeState {
        list: vec![gnome_path("fsc-type")],
        bound: vec![
            ("org.gnome.desktop.wm.keybindings something".into(), "<Shift><Alt>a".into()),
            (format!("custom shortcut {} ('fsc type')", gnome_path("fsc-type")), "<Alt>a".into()),
        ],
    });
    assert_eq!(binding(Desktop::Gnome, &s.env, &keys()).unwrap().clashes.len(), 1);
    let removal = removal(Desktop::Gnome, &s.env).unwrap();
    assert_eq!(removal.changes.len(), 16, "a list update and three resets for each of fsc's entries");
}

#[test]
fn kde_launcher_entries() {
    let s = Scratch::new("kde");
    s.write(
        ".config/kglobalshortcutsrc",
        "[kwin]\nGrid View=Meta+G,Meta+G,Toggle Grid View\nOther=Alt+A\\tMeta+F2,none,Thing\n\n[services][dev.fsc.keys.type.desktop]\n_launch=Alt+A\n",
    );
    let plan = binding(Desktop::Kde, &s.env, &keys()).unwrap();
    assert_eq!(plan.clashes.len(), 1, "{:?}", plan.clashes);
    assert!(plan.clashes[0].contains("[kwin] Other"));
    apply_files(&plan.changes);
    let talk = s.read(".local/share/applications/dev.fsc.keys.talk.desktop");
    assert!(talk.contains("\nExec=fsc listen\n") && talk.contains("\nX-KDE-Shortcuts=Alt+Shift+A\n"));
    assert!(talk.contains("X-KDE-GlobalAccel-CommandShortcut=true"));
    apply_files(&removal(Desktop::Kde, &s.env).unwrap().changes);
    assert!(!s.env.data.join("applications/dev.fsc.keys.talk.desktop").exists());
}

#[test]
fn cosmic_keeps_the_users_shortcuts() {
    let s = Scratch::new("cosmic");
    s.write(
        "usr/share/cosmic/com.system76.CosmicSettings.Shortcuts/v1/defaults",
        "{\n    (modifiers: [Super], key: \"a\"): System(AppLibrary),\n    (modifiers: [Alt], key: \"F4\"): Close,\n}\n",
    );
    let custom = ".config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/custom";
    s.write(custom, "{\n    (\n        modifiers: [\n            Super,\n        ],\n        key: \"t\",\n    ): Spawn(\"kitty\"),\n}");
    let plan = binding(Desktop::Cosmic, &s.env, &keys()).unwrap();
    assert!(plan.clashes.is_empty(), "{:?}", plan.clashes);
    apply_files(&plan.changes);
    let text = s.read(custom);
    let entries = ron_entries(&text, '{', '}').unwrap();
    assert_eq!(entries.len(), 6);
    assert!(entries[0].contains("Spawn(\"kitty\")"));
    assert_eq!(entries[1], "(modifiers: [Alt], key: \"a\"): Spawn(\"fsc type\")");
    assert_eq!(entries[3], "(modifiers: [Alt], key: \"s\"): Spawn(\"fsc look\")");
    assert_eq!(entries[4], "(modifiers: [Alt, Shift], key: \"d\"): Spawn(\"fsc dictate\")");
    let rules = s.read(".config/cosmic/com.system76.CosmicSettings.WindowRules/v1/tiling_exception_custom");
    assert_eq!(rules, "[\n    (appid: \"^dev\\\\.fsc\\\\.FishsticksAndCustard$\", title: \"^Custard Fish$\", enabled: true),\n]\n");
    // Again: replaced, not added twice.
    apply_files(&binding(Desktop::Cosmic, &s.env, &keys()).unwrap().changes);
    assert_eq!(ron_entries(&s.read(custom), '{', '}').unwrap().len(), 6);

    apply_files(&removal(Desktop::Cosmic, &s.env).unwrap().changes);
    let left = ron_entries(&s.read(custom), '{', '}').unwrap();
    assert_eq!(left.len(), 1);
    assert!(left[0].contains("kitty"));

    // Alt+F4 is COSMIC's, so it can't be the type key.
    let k = Keys::from_config("alt+f4", "", "", "", "").unwrap();
    assert_eq!(binding(Desktop::Cosmic, &s.env, &k).unwrap().clashes.len(), 1);
}

#[test]
fn removing_a_line_restores_the_file() {
    assert_eq!(without_line("a\nb\n\ninclude x\n", "include x"), "a\nb\n");
    assert_eq!(without_line("a\n", "include x"), "a\n");
    assert_eq!(without_line("include x\n", "include x"), "");
}

#[test]
fn fscd_starts_recognised() {
    assert!(starts_fscd("hl.exec_cmd(\"fscd\")"));
    assert!(starts_fscd("exec /usr/bin/fscd"));
    assert!(starts_fscd("spawn-at-startup \"fscd\""));
    assert!(starts_fscd("Exec=fscd"));
    assert!(!starts_fscd("exec fscd --self-test"));
    assert!(!starts_fscd("bindsym Mod1+a exec fsc type"));
}

#[test]
fn autostart_entry_on_gnome_kde_cosmic() {
    let s = Scratch::new("autostart-xdg");
    let plan = autostart_on(Desktop::Kde, &s.env).unwrap();
    assert!(plan.clashes.is_empty());
    apply_files(&plan.changes);
    let entry = s.read(".config/autostart/dev.fsc.FishsticksAndCustard.desktop");
    assert!(entry.contains("\nExec=fscd\n") && entry.contains("[Desktop Entry]"));
    assert!(entry.starts_with("# Written by `fsc autostart on`") && entry.contains("`fsc autostart off`"));
    // Rerun: still nothing else starting it, ours is replaced.
    assert!(autostart_on(Desktop::Gnome, &s.env).unwrap().clashes.is_empty());
    apply_files(&autostart_off(Desktop::Cosmic, &s.env).unwrap().changes);
    assert!(!s.env.config.join("autostart/dev.fsc.FishsticksAndCustard.desktop").exists());
    assert!(autostart_off(Desktop::Gnome, &s.env).unwrap().changes.is_empty());

    // Someone else's entry that starts fscd; a hidden one doesn't count.
    s.write(".config/autostart/mine.desktop", "[Desktop Entry]\nExec=/usr/bin/fscd\n");
    s.write(".config/autostart/off.desktop", "[Desktop Entry]\nExec=fscd\nHidden=true\n");
    let plan = autostart_on(Desktop::Gnome, &s.env).unwrap();
    assert_eq!(plan.clashes.len(), 1, "{:?}", plan.clashes);
    assert!(plan.clashes[0].ends_with("mine.desktop"));
}

/// A systemd user service that starts fscd (Home Manager's) counts, on every
/// desktop, once enabled.
#[test]
fn autostart_sees_a_systemd_service() {
    let s = Scratch::new("autostart-systemd");
    let unit = "[Service]\nExecStart=/nix/store/x-bash/bin/bash -lc 'exec /nix/store/y-fsc/bin/fscd'\n";
    s.write(".config/systemd/user/fscd.service", unit);
    assert!(autostart_on(Desktop::Kde, &s.env).unwrap().clashes.is_empty(), "not enabled");
    s.write(".config/systemd/user/graphical-session.target.wants/fscd.service", unit);
    s.write(".config/sway/config", "exec waybar\n");
    for desktop in [Desktop::Kde, Desktop::Sway] {
        let plan = autostart_on(desktop, &s.env).unwrap();
        assert_eq!(plan.clashes.len(), 1, "{:?}", plan.clashes);
        let found = std::path::Path::new(&plan.clashes[0]);
        assert!(found.ends_with(std::path::Path::new("graphical-session.target.wants").join("fscd.service")), "{found:?}");
    }
}

#[test]
fn autostart_in_compositor_configs() {
    let s = Scratch::new("autostart-comp");
    let own = "hl.bind(\"SUPER + Q\", hl.dsp.exec_cmd(\"kitty\"))\n";
    s.write(".config/hypr/hyprland.lua", own);
    apply_files(&autostart_on(Desktop::Hyprland, &s.env).unwrap().changes);
    assert!(s.read(".config/hypr/fsc-autostart.lua").contains("hl.on(\"hyprland.start\", function()\n    hl.exec_cmd(\"fscd\")\nend)"));
    // The keys file sits beside it; each has its own line.
    apply_files(&binding(Desktop::Hyprland, &s.env, &keys()).unwrap().changes);
    let main = s.read(".config/hypr/hyprland.lua");
    assert!(main.contains("fsc-autostart.lua\") -- Custard Fish autostart") && main.contains("fsc-keys.lua"));
    apply_files(&autostart_off(Desktop::Hyprland, &s.env).unwrap().changes);
    assert!(!s.read(".config/hypr/hyprland.lua").contains("fsc-autostart"));
    apply_files(&removal(Desktop::Hyprland, &s.env).unwrap().changes);
    assert_eq!(s.read(".config/hypr/hyprland.lua"), own);

    s.write(".config/sway/config", "exec waybar\n");
    apply_files(&autostart_on(Desktop::Sway, &s.env).unwrap().changes);
    assert_eq!(s.read(".config/sway/fsc-autostart").lines().last(), Some("exec fscd"));
    apply_files(&autostart_off(Desktop::Sway, &s.env).unwrap().changes);
    assert_eq!(s.read(".config/sway/config"), "exec waybar\n");

    s.write(".config/niri/config.kdl", "spawn-at-startup \"fscd\"\n");
    let plan = autostart_on(Desktop::Niri, &s.env).unwrap();
    assert_eq!(plan.clashes.len(), 1, "the user already starts it");
}

/// Hyprland's own config joins its keys from a variable.
#[test]
fn hyprland_keys_joined_from_a_variable() {
    let s = Scratch::new("hypr-vars");
    s.write(
        ".config/hypr/hyprland.lua",
        "local mainMod = \"SUPER\" -- the Windows key\nlocal other = 'ALT'\nhl.bind(mainMod .. \" + A\", hl.dsp.exec_cmd(menu))\n\
         local b = hl.bind(other .. ' + SHIFT + ' .. \"D\", hl.dsp.window.close())\nhl.bind(unknown .. \" + X\", x)\n",
    );
    let k = Keys::from_config("super+a", "super+x", "", "alt+shift+d", "").unwrap();
    let clashes = binding(Desktop::Hyprland, &s.env, &k).unwrap().clashes;
    assert_eq!(clashes.len(), 2, "{clashes:?}");
    assert!(clashes[0].starts_with("Super+A is already used") && clashes[1].starts_with("Alt+Shift+D is already used"));
}

/// Sway reads the first of these there is, so that's the one to add to.
#[test]
fn sway_config_is_the_one_sway_reads() {
    let s = Scratch::new("sway-order");
    s.write(".config/i3/config", "exec waybar\n");
    assert_eq!(sway_config(&s.env), Some(under(&s.env.config, "i3/config")));
    let xdg = s.write(".config/sway/config", "exec waybar\n");
    assert_eq!(sway_config(&s.env), Some(under(&s.env.config, "sway/config")));
    apply_files(&binding(Desktop::Sway, &s.env, &keys()).unwrap().changes);
    // Bound there, then a ~/.sway/config takes over: it's still taken out.
    let home = s.write(".sway/config", "exec waybar\n");
    assert_eq!(sway_config(&s.env), Some(under(&s.env.home, ".sway/config")));
    apply_files(&removal(Desktop::Sway, &s.env).unwrap().changes);
    assert_eq!(std::fs::read_to_string(xdg).unwrap(), "exec waybar\n");
    assert_eq!(std::fs::read_to_string(home).unwrap(), "exec waybar\n");
}

/// A default the user turned off in COSMIC's settings is free, and its entry
/// makes way for ours.
#[test]
fn cosmic_key_turned_off_is_free() {
    let s = Scratch::new("cosmic-off");
    s.write("usr/share/cosmic/com.system76.CosmicSettings.Shortcuts/v1/defaults", "{(modifiers: [Alt], key: \"a\"): System(AppLibrary)}");
    assert_eq!(binding(Desktop::Cosmic, &s.env, &keys()).unwrap().clashes.len(), 1);
    let custom = ".config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/custom";
    s.write(custom, "{(modifiers: [Alt], key: \"a\"): Disable, (modifiers: [Super], key: \"q\"): Disable}");
    let plan = binding(Desktop::Cosmic, &s.env, &keys()).unwrap();
    assert!(plan.clashes.is_empty(), "{:?}", plan.clashes);
    apply_files(&plan.changes);
    let entries = ron_entries(&s.read(custom), '{', '}').unwrap();
    assert_eq!(entries.iter().filter(|e| cosmic_combo(e) == Some(combo("alt+a"))).count(), 1);
    assert!(entries.iter().any(|e| cosmic_off(e) && cosmic_combo(e) == Some(combo("super+q"))));
}

/// A file that can't be read isn't taken for an empty one and written over.
#[test]
fn unreadable_cosmic_file_is_an_error() {
    let s = Scratch::new("cosmic-unreadable");
    let path = s.write(".config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/custom", "");
    std::fs::write(path, [0xff, 0xfe, b'{', b'}']).unwrap();
    assert!(binding(Desktop::Cosmic, &s.env, &keys()).is_err());
}

/// A change that didn't work out leaves every file as it was, an earlier
/// run's keys included, and a linked config stays a link.
#[test]
fn files_are_put_back() {
    let s = Scratch::new("put-back");
    let main = s.write(".config/sway/config", "exec waybar\n");
    apply_files(&binding(Desktop::Sway, &s.env, &keys()).unwrap().changes);
    let (config, bound) = (std::fs::read(&main).unwrap(), s.read(".config/sway/fsc-keys"));
    let new = under(&s.env.config, "sway/new");
    let mut changes = binding(Desktop::Sway, &s.env, &Keys::from_config("alt+f5", "", "", "", "").unwrap()).unwrap().changes;
    changes.push(Change::Write { path: new.clone(), text: "x".into() });
    let before = Before::of(&changes).unwrap();
    apply_files(&changes);
    assert_ne!(s.read(".config/sway/fsc-keys"), bound);
    before.put_back().unwrap();
    assert_eq!(s.read(".config/sway/fsc-keys"), bound);
    assert_eq!(std::fs::read(&main).unwrap(), config);
    assert!(!new.exists());
}

#[cfg(unix)]
#[test]
fn a_linked_file_stays_a_link() {
    let s = Scratch::new("link");
    let real = s.write("dotfiles/custom", "old");
    let link = s.env.home.join("custom");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    apply(&[Change::Edit { path: link.clone(), text: "new".into(), what: String::new() }]).unwrap();
    assert!(link.is_symlink());
    assert_eq!(std::fs::read_to_string(real).unwrap(), "new");
}

/// Turning autostart off says what else starts fscd.
#[test]
fn autostart_off_names_other_starters() {
    let s = Scratch::new("autostart-others");
    s.write(".config/sway/config", "exec fscd\n");
    let plan = autostart_off(Desktop::Sway, &s.env).unwrap();
    assert!(plan.changes.is_empty());
    assert!(plan.notes.len() == 1 && plan.notes[0].contains("sway/config line 1") || cfg!(windows), "{:?}", plan.notes);
    s.write(".config/autostart/mine.desktop", "[Desktop Entry]\nExec=fscd\nX-GNOME-Autostart-enabled=false\n");
    assert!(autostart_off(Desktop::Gnome, &s.env).unwrap().notes.is_empty());
}
