//! Desktop entries, their icons, and the choice of a default program.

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
