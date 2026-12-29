//! Desktop entries, their icons, and the choice of a default program.

use std::os::unix::net::UnixListener;

use super::*;

const ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Viewer\n\
    Exec=view --file %f\nTerminal=true\nIcon=view\nMimeType=text/plain;\n";

fn png(shade: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x30\0\0\0\x30".to_vec();
    bytes.push(shade);
    bytes.extend(b"\0\0\0\0IEND\xaeB`\x82");
    bytes
}

fn viewer(entry: String, icon: Option<Vec<u8>>) -> Offer {
    let icons = icon.map(|icon| ("/usr/share/icons/hicolor/48x48/apps/view.png", icon));
    Offer {
        commands: vec![("/usr/bin/view", "#!/bin/sh\n".to_owned())],
        desktop_files: vec![("/usr/share/applications/view.desktop", entry)],
        icons: icons.into_iter().collect(),
        ..Offer::default()
    }
}

fn shell() -> Shell {
    let shell = Shell::with_world();
    shell
        .world()
        .offer("viewer", viewer(ENTRY.to_owned(), Some(png(1))));
    for environment in ["work", "play"] {
        shell.change(&format!("install viewer --env {environment}"));
    }
    shell
}

/// Everything in the user's directories, with its contents.
fn files(shell: &Shell) -> BTreeMap<PathBuf, Vec<u8>> {
    let places = shell.places();
    let mut found = BTreeMap::new();
    let mut open = vec![places.applications, places.icons];
    while let Some(directory) = open.pop() {
        for entry in fs::read_dir(directory).into_iter().flatten() {
            let path = entry.unwrap().path();
            // The desktop's own index of these files.
            if path.is_dir() {
                open.push(path);
            } else if path.file_name().unwrap() != "mimeinfo.cache" {
                found.insert(path.clone(), fs::read(path).unwrap());
            }
        }
    }
    found
}

fn export(shell: &Shell, environment: &str) -> Value {
    let made = shell.ask(&format!("export viewer --desktop --env {environment}"));
    assert_eq!(made["status"], "success", "{made:#}");
    made["payload"]["change"]["export"].clone()
}

#[test]
fn two_roots_have_two_entries_and_one_icon() {
    let shell = shell();
    let places = shell.places();
    fs::create_dir_all(&places.applications).unwrap();
    let foreign = places.applications.join("view.desktop");
    fs::write(&foreign, "not Scud's").unwrap();
    let (work, play) = (export(&shell, "work"), export(&shell, "play"));
    let name = |export: &Value| export["name"].as_str().unwrap().to_owned();
    assert_ne!(name(&work), name(&play));
    let entry = places.applications.join(name(&work) + ".desktop");
    let text = fs::read_to_string(&entry).unwrap();
    for line in [
        "Name=Viewer (ubuntu 24.04, work)".to_owned(),
        format!(
            "Exec={} launch {} -- --file %f",
            places.launcher.display(),
            work["id"].as_str().unwrap()
        ),
        "Terminal=true".to_owned(),
        "MimeType=text/plain;".to_owned(),
        format!("X-Scud-Environment={}", shell.environment("work")),
        "X-Scud-Package=ubuntu:viewer".to_owned(),
        format!(
            "X-Scud-Program={}",
            work["provider"]["executable"].as_str().unwrap()
        ),
    ] {
        assert!(text.lines().any(|own| own == line), "{line}\n{text}");
    }
    // Two entries, the one of somebody else, and one icon.
    assert_eq!(files(&shell).len(), 4);
    let icon = &work["files"][1];
    assert_eq!(icon, &play["files"][1]);
    assert!(text.contains("Icon=scud-"), "{text}");

    shell.ask(&format!("unexport {}", name(&work)));
    let left = files(&shell);
    assert_eq!(left.len(), 3);
    assert!(left.contains_key(std::path::Path::new(icon["path"].as_str().unwrap())));
    assert_eq!(left[&foreign], b"not Scud's");
    // The file of somebody else is no place for an entry.
    let taken = shell.ask("export viewer --desktop --env work --as view");
    assert_eq!(code(&taken), "export-file-exists");
    assert_eq!(files(&shell), left);
    shell.ask(&format!("unexport {}", name(&play)));
    assert_eq!(files(&shell).into_keys().collect::<Vec<_>>(), [foreign]);
}

#[test]
fn an_entry_that_scud_does_not_understand_is_refused() {
    let shell = Shell::with_world();
    for (at, (part, instead)) in [
        ("%f", "%x"),
        ("Terminal=true", "Terminal=false"),
        ("Exec=view", "Exec=/usr/lib/viewer/helper"),
    ]
    .into_iter()
    .enumerate()
    {
        let name = ["one", "two", "three"][at];
        shell
            .world()
            .offer(name, viewer(ENTRY.replace(part, instead), None));
        shell.change(&format!("install {name} --env work"));
        let refused = shell.ask(&format!("export {name} --desktop --env work"));
        assert_eq!(code(&refused), "desktop-entry-unsupported", "{instead}");
    }
    assert!(files(&shell).is_empty());
    assert_eq!(shell.ask("exports")["payload"]["exports"], json!([]));
    assert_eq!(
        code(&shell.ask("export jq --desktop --env work")),
        "package-not-installed"
    );
}

/// The program has the screen only if somebody gave it to this export, and only while it runs.
#[test]
fn a_program_with_a_window_gets_the_display_that_somebody_gave_it() {
    let mut shell = Shell::with_world();
    let [inside, seen] = ["inside", "seen"].map(|name| shell.path(name));
    fs::create_dir_all(&inside).unwrap();
    shell.runtime.held().sockets.clone_from(&inside);
    let script = format!(
        "#!/bin/sh\necho \"${{DISPLAY-none}}\" > {}\ntest -S {}/X${{DISPLAY#:}} && exit 7\n",
        seen.display(),
        inside.display()
    );
    let window = Offer {
        commands: vec![("/usr/bin/view", script)],
        ..viewer(ENTRY.replace("Terminal=true\n", ""), None)
    };
    shell.world().offer("viewer", window);
    shell.change("install viewer --env work");

    let asked = "export viewer --desktop --env work";
    assert_eq!(code(&shell.ask(asked)), "desktop-entry-unsupported");
    for other in ["sound", "project=/tmp", "display:ro", "screen"] {
        let refused = shell.ask(&format!("{asked} --share {other}"));
        assert_eq!(code(&refused), "share-refused", "{other}");
    }
    assert!(files(&shell).is_empty());
    let made = shell.ask(&format!("{asked} --share display"));
    assert_eq!(made["status"], "success");
    assert_eq!(code(&made), "display-shared");
    let warning = made["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        warning.contains("type and click in them, so it can do whatever you can do"),
        "{warning}"
    );
    let export = &made["payload"]["change"]["export"];
    assert_eq!(export["display"], true);
    let text = String::from_utf8(files(&shell).into_values().next().unwrap()).unwrap();
    assert!(text.contains("\nTerminal=false\n"), "{text}");
    // A command of the same program is another export, which nobody gave the screen.
    let command = shell.ask("export viewer --env work --as plain");
    let command = &command["payload"]["change"]["export"];
    assert_eq!(command["display"], false);

    let name = export["name"].as_str().unwrap();
    // Forgets the calls of before.
    shell.starts();
    for (display, reason) in [(None, "not set"), (Some(":4"), "no X server answers")] {
        shell.display = display.map(str::to_owned);
        let (end, message) = shell.launch(name, &[]);
        assert_eq!(end, End::Program(125), "{message}");
        assert!(message.contains(reason), "{message}");
    }
    assert_eq!(shell.starts(), 0, "nothing was started for it");
    fs::create_dir_all(shell.path("displays")).unwrap();
    let _server = UnixListener::bind(shell.path("displays/X4")).unwrap();
    assert_eq!(shell.launch(name, &[]).0, End::Program(7));
    let own = fs::read_to_string(&seen).unwrap();
    assert!(own.starts_with(':') && own != ":4\n", "{own}");
    assert_eq!(fs::read_dir(&inside).unwrap().count(), 0);
    shell.launch("plain", &[]);
    assert_eq!(fs::read_to_string(&seen).unwrap(), "none\n");

    // The same request without the word takes the screen back.
    shell.ask("export viewer --env work --as plain --share display");
    let back = shell.ask("export viewer --env work --as plain");
    let change = &back["payload"]["change"];
    assert_eq!(change["effect"], "updated");
    assert_eq!(change["export"]["display"], false);
}

#[test]
fn without_a_usable_icon_the_theme_has_one() {
    for icon in [None, Some(b"<svg/>".to_vec())] {
        let shell = Shell::with_world();
        shell
            .world()
            .offer("viewer", viewer(ENTRY.to_owned(), icon));
        shell.change("install viewer --env work");
        export(&shell, "work");
        let written = files(&shell);
        assert_eq!(written.len(), 1, "only the entry");
        let text = String::from_utf8(written.into_values().next().unwrap()).unwrap();
        assert!(text.contains("\nIcon=application-x-executable\n"), "{text}");
    }
}

#[test]
fn a_default_program_is_the_users_choice() {
    let mut shell = shell();
    let places = shell.places();
    let system = "[Default Applications]\ntext/plain=host.desktop\n";
    fs::create_dir_all(places.handlers.parent().unwrap()).unwrap();
    fs::write(&places.system_handlers[0], system).unwrap();
    let work = export(&shell, "work");
    let name = work["name"].as_str().unwrap().to_owned();
    assert!(!places.handlers.exists(), "a new entry is no new default");

    let line = format!("exports {name} --default-for text/plain");
    let shown = shell.ask(&line);
    let handler = &shown["payload"]["handler"];
    assert_eq!(handler["applied"], false);
    assert_eq!(handler["current"]["entry"], "host.desktop");
    assert_eq!(handler["proposed"], format!("{name}.desktop"));
    // Somebody says no, and nobody can be asked.
    shell.answer = Some(false);
    assert!(shell.text(&line).contains("Nothing was changed."));
    assert!(shell.asked.lock().unwrap().contains("host.desktop"));
    shell.answer = None;
    shell.text(&line);
    assert!(!places.handlers.exists());

    let own = "[Added Associations]\ntext/plain=other.desktop;\n\n\
        [Default Applications]\nimage/png=pictures.desktop\ntext/plain=editor.desktop;\n";
    fs::write(&places.handlers, own).unwrap();
    shell.answer = Some(true);
    shell.text(&line);
    let chosen = fs::read_to_string(&places.handlers).unwrap();
    assert_eq!(
        chosen,
        own.replace("editor.desktop;", &format!("{name}.desktop"))
    );
    assert_eq!(shell.ask(&line)["status"], "unchanged");
    shell.ask(&format!("unexport {name}"));
    assert_eq!(fs::read_to_string(&places.handlers).unwrap(), own);

    // A later choice of the user is not taken back.
    let work = export(&shell, "work");
    let name = work["name"].as_str().unwrap();
    shell.ask(&format!("exports {name} --default-for text/plain --yes"));
    let later = own.replace("editor", "newer");
    fs::write(&places.handlers, &later).unwrap();
    shell.ask(&format!("unexport {name}"));
    assert_eq!(fs::read_to_string(&places.handlers).unwrap(), later);
    assert_eq!(
        fs::read_to_string(&places.system_handlers[0]).unwrap(),
        system
    );
}

#[test]
fn an_edited_entry_is_reported_and_stays() {
    let shell = shell();
    let work = export(&shell, "work");
    let entry = PathBuf::from(work["files"][0]["path"].as_str().unwrap());
    let edited = fs::read_to_string(&entry).unwrap() + "Comment=my own words\n";
    fs::write(&entry, &edited).unwrap();
    let removed = shell.change("remove viewer --env work");
    let change = &removed["payload"]["exports"][0];
    assert_eq!(change["effect"], "retired");
    assert_eq!(change["keptFiles"], json!([entry]));
    assert_eq!(fs::read_to_string(&entry).unwrap(), edited);
    // The icon was as Scud wrote it, and nobody else had it.
    assert_eq!(files(&shell).len(), 1);
}

/// The same request again takes over what the package has changed, but no edited file.
#[test]
fn an_export_can_be_made_again() {
    let shell = shell();
    let before = export(&shell, "work");
    let name = before["name"].as_str().unwrap();
    let changed = ENTRY.replace("Name=Viewer", "Name=Better");
    shell.world().offer("viewer", viewer(changed, Some(png(2))));
    *shell.world().version.write().unwrap() = "2.0-1".to_owned();
    shell.change("update --env work");
    let line = "export viewer --desktop --env work";
    let made = shell.ask(line);
    let change = &made["payload"]["change"];
    assert_eq!(
        (&change["effect"], &change["export"]["id"]),
        (&json!("updated"), &before["id"])
    );
    let written = files(&shell);
    assert_eq!(written.len(), 2, "one entry and the new icon");
    let entry = shell.places().applications.join(format!("{name}.desktop"));
    let text = String::from_utf8(written[&entry].clone()).unwrap();
    assert!(text.contains("Name=Better"), "{text}");
    assert_eq!(findings(&shell, name), []);

    // One name is one export, whatever kind it is.
    let taken = shell.ask(&format!("export viewer --env work --as {name}"));
    assert_eq!(code(&taken), "export-name-taken");
    fs::write(&entry, "my own").unwrap();
    assert_eq!(code(&shell.ask(line)), "export-file-exists");
    assert_eq!(fs::read_to_string(&entry).unwrap(), "my own");
}

/// If the new files cannot be written, everything is as before.
#[test]
fn an_export_that_cannot_be_made_again_keeps_its_files() {
    let shell = shell();
    let before = export(&shell, "work");
    let name = before["name"].as_str().unwrap();
    let old = files(&shell);
    let changed = ENTRY.replace("Name=Viewer", "Name=Better");
    shell.world().offer("viewer", viewer(changed, Some(png(2))));
    *shell.world().version.write().unwrap() = "2.0-1".to_owned();
    shell.change("update --env work");
    // The entry is written first. The icon has no place for its copy.
    let digest = scud_core::Digest::of(png(2));
    let obstacle = shell
        .places()
        .records
        .join("files")
        .join(digest.to_string());
    fs::create_dir(&obstacle).unwrap();
    for environment in ["work", "play"] {
        let line = format!("export viewer --desktop --env {environment}");
        assert_eq!(code(&shell.ask(&line)), "export-files-unusable");
        assert_eq!(files(&shell), old);
    }
    let known = shell.ask("exports");
    let known = known["payload"]["exports"].as_array().unwrap();
    assert_eq!((known.len(), &known[0]["files"]), (1, &before["files"]));
    assert_eq!(findings(&shell, name), []);
    // There still is a copy of each file.
    fs::remove_file(before["files"][0]["path"].as_str().unwrap()).unwrap();
    shell.ask(&format!("exports {name} --repair"));
    assert_eq!(files(&shell), old);
    fs::remove_dir(&obstacle).unwrap();
    let made = shell.ask("export viewer --desktop --env work");
    assert_eq!(made["payload"]["change"]["effect"], "updated");
}

#[test]
fn an_entry_of_the_system_keeps_its_id() {
    let shell = shell();
    let places = shell.places();
    let [local, system] = &places.system_applications[..] else {
        panic!("two directories");
    };
    for file in [
        local.join("libreoffice-calc.desktop"),
        system.join("kde/games/chess.desktop"),
        places.applications.join("wine/notes-old.desktop"),
    ] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "not Scud's").unwrap();
    }
    let before = files(&shell);
    for name in ["libreoffice-calc", "kde-games-chess", "wine-notes-old"] {
        for decided in ["", " --override", " --dry-run"] {
            let line = format!("export viewer --desktop --env work --as {name}{decided}");
            let refused = shell.ask(&line);
            assert_eq!(code(&refused), "export-would-shadow", "{line}");
        }
    }
    assert_eq!(files(&shell), before);
    assert_eq!(shell.ask("exports")["payload"]["exports"], json!([]));
    // Parts of an ID are no ID, and a command has no such names.
    for line in [
        "export viewer --desktop --env work --as games-chess",
        "export viewer --env work --as libreoffice-calc",
    ] {
        assert_eq!(shell.ask(line)["status"], "success", "{line}");
    }
    assert_eq!(
        shell.ask("export viewer --desktop --env work --as games-chess")["status"],
        "unchanged"
    );
}

#[test]
fn a_default_can_change_between_two_entries() {
    let shell = shell();
    let handlers = shell.places().handlers;
    let read = || fs::read_to_string(&handlers).unwrap();
    let line = |name: &str| format!("[Default Applications]\ntext/plain={name}.desktop\n");
    let group = "[Default Applications]\n".to_owned();
    fs::create_dir_all(handlers.parent().unwrap()).unwrap();
    for before in [group.clone(), line("own")] {
        for order in [["one", "two"], ["two", "one"]] {
            fs::write(&handlers, &before).unwrap();
            for (name, environment) in [("one", "work"), ("two", "play")] {
                shell.ask(&format!(
                    "export viewer --desktop --env {environment} --as {name}"
                ));
            }
            for name in ["one", "two", "one"] {
                let choose = format!("exports {name} --default-for text/plain --yes");
                let chosen = shell.ask(&choose);
                assert_eq!(chosen["payload"]["handler"]["applied"], true, "{name}");
                assert_eq!(read(), line(name));
                assert_eq!(shell.ask(&choose)["status"], "unchanged");
            }
            shell.ask(&format!("unexport {}", order[0]));
            // The other one is the default now, or still.
            assert_eq!(read(), line(order[1]));
            shell.ask(&format!("unexport {}", order[1]));
            assert_eq!(read(), before, "{order:?}");
        }
    }
}

#[test]
fn the_users_file_of_defaults_stays_the_same_file() {
    let shell = shell();
    let handlers = shell.places().handlers;
    let real = shell.path("home/dotfiles/mimeapps.list");
    fs::create_dir_all(real.parent().unwrap()).unwrap();
    let own = "[Default Applications]\ntext/plain=own.desktop\n";
    fs::write(&real, own).unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink("dotfiles/mimeapps.list", &handlers).unwrap();
    export(&shell, "work");
    let name = shell.ask("exports")["payload"]["exports"][0]["name"].clone();
    let name = name.as_str().unwrap();
    let expect = |text: &str| {
        assert!(handlers.is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), text);
        let mode = fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    };
    let choose = format!("exports {name} --default-for text/plain --yes");
    shell.ask(&choose);
    expect(&own.replace("own", name));
    shell.ask(&format!("unexport {name}"));
    expect(own);
    // A link to nothing is no file that Scud could keep.
    export(&shell, "work");
    fs::remove_file(&real).unwrap();
    assert_eq!(code(&shell.ask(&choose)), "export-files-unusable");
    assert!(handlers.is_symlink() && !real.exists());
}

/// One export with a problem does not keep the others.
#[test]
fn a_removal_retires_every_export_that_it_can() {
    let shell = shell();
    let handlers = shell.places().handlers;
    for name in ["one", "two", "three"] {
        shell.ask(&format!("export viewer --env work --as {name}"));
    }
    shell.ask("unexport one");
    shell.ask("export viewer --desktop --env work --as entry");
    shell.ask("exports entry --default-for text/plain --yes");
    shell.ask("export viewer --env work --as last");
    fs::remove_file(&handlers).unwrap();
    fs::create_dir(&handlers).unwrap();
    let removed = shell.change("remove viewer --env work");
    assert_eq!(code(&removed), "export-files-unusable");
    assert_eq!(removed["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(removed["payload"]["exports"].as_array().unwrap().len(), 3);
    let left = shell.ask("exports");
    let left = left["payload"]["exports"].as_array().unwrap();
    assert_eq!((left.len(), &left[0]["name"]), (1, &json!("entry")));
    // Once the reason is gone, so is the export.
    fs::remove_dir(&handlers).unwrap();
    assert_eq!(shell.ask("unexport entry")["status"], "success");
    assert!(files(&shell).is_empty());
}
