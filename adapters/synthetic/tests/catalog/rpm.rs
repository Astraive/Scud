//! A source with RPM's metadata, beside one with Debian's.

use super::*;

const CPE: &str = "cpe:/o:fedoraproject:fedora:43";

fn package(name: &str, epoch: u32, version: &str, arch: &str) -> String {
    let (version, release) = version.split_once('-').unwrap();
    format!(
        "<package type=\"rpm\">\n  <name>{name}</name>\n  <arch>{arch}</arch>\n  \
         <version epoch=\"{epoch}\" ver=\"{version}\" rel=\"{release}\"/>\n  \
         <checksum type=\"sha256\" pkgid=\"YES\">{}</checksum>\n  \
         <summary>JSON &amp; more</summary>\n  <url>https://jq.example</url>\n  \
         <size package=\"217000\" installed=\"440000\" archive=\"441000\"/>\n  \
         <location href=\"Packages/j/{name}.rpm\"/>\n  <format>\n    \
         <rpm:license>MIT AND ICU</rpm:license>\n    \
         <rpm:provides><rpm:entry name=\"bundled(oniguruma)\"/></rpm:provides>\n  \
         </format>\n</package>",
        Digest::of(format!("{name} {epoch} {version} {arch}"))
    )
}

/// openSUSE names its files by SHA-512, in the list of files and in the list of packages.
fn sha512(contents: &[u8]) -> String {
    let mut child = Command::new("sha512sum")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(contents).unwrap();
    let output = child.wait_with_output().unwrap();
    String::from_utf8(output.stdout).unwrap()[..128].to_owned()
}

fn publish(mirror: &Path, key: &Key, cpe: &str, packages: &[String]) {
    let data = mirror.join("repodata");
    fs::create_dir_all(&data).unwrap();
    let text = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<metadata \
         xmlns=\"http://linux.duke.edu/metadata/common\" \
         xmlns:rpm=\"http://linux.duke.edu/metadata/rpm\" packages=\"{}\">\n{}\n</metadata>",
        packages.len(),
        packages.join("\n")
    );
    let list = data.join("primary.xml.gz");
    gzip(&text, &list);
    let index = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<repomd \
         xmlns=\"http://linux.duke.edu/metadata/repo\">\n<revision>1</revision>\n\
         <tags><distro cpeid=\"{cpe}\">Test</distro></tags>\n<data type=\"primary\">\n  \
         <checksum type=\"sha256\">{}</checksum>\n  \
         <location href=\"repodata/primary.xml.gz\"/>\n  <timestamp>1586476800</timestamp>\n  \
         <size>{}</size>\n</data>\n</repomd>\n",
        Digest::of_file(&list).unwrap(),
        fs::metadata(&list).unwrap().len()
    );
    sign(mirror, key, &index);
}

fn sign(mirror: &Path, key: &Key, index: &str) {
    let data = mirror.join("repodata");
    let index_file = data.join("repomd.xml");
    fs::write(&index_file, index).unwrap();
    let signature = data.join("repomd.xml.asc");
    key.gpg(&[
        "--output",
        signature.to_str().unwrap(),
        "--armor",
        "--detach-sign",
        index_file.to_str().unwrap(),
    ]);
}

fn table(id: &str, mirror: &Path, key: &Key) -> String {
    format!(
        "[[sources]]\nid = {id:?}\necosystem = \"rpm\"\ndistribution = \"fedora\"\nrelease = \"43\"\n\
         origin = {CPE:?}\narch = \"x86_64\"\nrepositories = [\"everything\"]\n\
         mirrors = [\"file://{}\"]\nkeyring = {:?}\n",
        mirror.display(),
        key.keyring()
    )
}

/// The same name and version text from pacman, Ubuntu and Fedora.
#[test]
fn three_authorities_with_the_same_text_stay_three_packages() {
    let mut ubuntu = noble();
    ubuntu.pages[0].1 = super::package("jq", "1.7.1-2", "");
    let (shell, key) = Shell::with_source("ubuntu-24.04", &ubuntu);
    let mirror = shell.mirror("fedora");
    let packages = [
        package("jq", 0, "1.7.1-2", "x86_64"),
        package("jq", 0, "1.7.1-2", "i686"),
        package("jq", 0, "1.7.1-2", "src"),
        package("oniguruma", 1, "6.9.10-1", "noarch"),
    ];
    publish(&mirror, &key, CPE, &packages);
    shell.configure(&[
        super::table(
            "ubuntu-24.04",
            &ubuntu,
            &[&shell.mirror("ubuntu-24.04")],
            &key,
        ),
        table("fedora-43", &mirror, &key),
    ]);
    shell.approve("fedora-43");
    let refreshed = shell.json("sources refresh --source fedora-43");
    assert_eq!(refreshed["status"], "success", "{refreshed}");
    let snapshot = &refreshed["payload"]["sources"][0]["snapshot"];
    assert_eq!(snapshot["records"], 2, "those for this architecture");
    assert_eq!(snapshot["publishedAt"], "2020-04-10T00:00:00Z");

    let result = shell.json("search jq --source arch --source ubuntu-24.04 --source fedora-43");
    let candidates = result["payload"]["candidates"].as_array().unwrap();
    let identities: Vec<_> = candidates
        .iter()
        .map(|found| {
            [
                "sourceId",
                "ecosystem",
                "distribution",
                "release",
                "repository",
                "name",
                "versionRaw",
                "arch",
            ]
            .map(|field| found[field].as_str().unwrap_or("-").to_owned())
            .join(" ")
        })
        .collect();
    assert_eq!(
        identities,
        [
            "arch synthetic - - extra jq 1.7.1-2 x86_64",
            "ubuntu-24.04 apt ubuntu 24.04 main jq 1.7.1-2 amd64",
            "fedora-43 rpm fedora 43 everything jq 1.7.1-2 x86_64"
        ]
    );
    // The last two have the same CPU as this machine, and still nowhere to go.
    for found in &candidates[1..] {
        assert_eq!(
            (&found["cpu"], &found["environments"]),
            (&json!("x86_64"), &json!([]))
        );
    }

    let detail = shell.json("info fedora-43:jq")["payload"]["package"].clone();
    assert_eq!(detail["raw"]["format"], "rpm-md-1");
    assert_eq!(detail["raw"]["text"], packages[0]);
    assert_eq!(detail["description"], "JSON & more");
    assert_eq!(detail["installedSizeRaw"], "440000 B");
    // The list shows a license. That is no permission to pass the package on.
    assert_eq!(detail["licenses"], json!(["MIT AND ICU"]));
    assert_eq!(detail["redistributable"], Value::Null);
    // A name that a package provides leads to it too.
    assert_eq!(shell.found("search fedora-43:oniguruma").len(), 2);
}

#[test]
fn rpm_versions_have_rpms_order() {
    let (shell, key) = (Shell::new(), Key::new());
    let mirror = shell.mirror("fedora");
    let packages = [
        package("jq", 0, "1.0^git2-1", "x86_64"),
        package("jq-next", 1, "0.1~rc1-1", "x86_64"),
    ];
    publish(&mirror, &key, CPE, &packages);
    shell.configure(&[table("fedora-43", &mirror, &key)]);
    shell.approve("fedora-43");
    shell.json("sources refresh --source fedora-43");
    let newest = "fedora-43:everything/jq-next 1:0.1~rc1-1";
    let other = "fedora-43:everything/jq 1.0^git2-1";
    for (constraint, expected) in [
        (">2-1", vec![newest]),
        (">=1.0", vec![other, newest]),
        ("<1.0.1", vec![other]),
        ("<1:0.1", vec![other, newest]),
    ] {
        let line = format!("search fedora-43:jq{constraint}");
        assert_eq!(shell.found(&line), expected, "{line}");
    }
}

#[test]
fn an_rpm_list_counts_only_with_a_signature_and_its_own_distribution() {
    let (shell, key) = (Shell::new(), Key::new());
    let mirror = shell.mirror("fedora");
    let packages = [package("jq", 0, "1.7.1-2", "x86_64")];
    publish(&mirror, &key, CPE, &packages);
    shell.configure(&[table("fedora-43", &mirror, &key)]);
    shell.approve("fedora-43");
    let data = mirror.join("repodata");
    let refresh = || {
        let result = shell.json("sources refresh --source fedora-43");
        codes(&result).first().map(|code| (*code).to_owned())
    };
    assert_eq!(refresh(), None);
    let digest = Digest::of("0").to_string();
    let damaged = packages[0].replace(&Digest::of("jq 0 1.7.1 x86_64").to_string(), &digest[1..]);
    let cases: [(&str, &dyn Fn()); 7] = [
        ("source-wrong-release", &|| {
            // A repository for other machines, which has something for every machine too.
            let others = [("jq", "aarch64"), ("jq-doc", "noarch"), ("jq", "src")];
            let others = others.map(|(name, arch)| package(name, 0, "1.7.1-2", arch));
            publish(&mirror, &key, CPE, &others);
        }),
        ("source-unavailable", &|| {
            fs::remove_file(data.join("repomd.xml.asc")).unwrap()
        }),
        ("source-signature-invalid", &|| {
            publish(&mirror, &Key::new(), CPE, &packages)
        }),
        ("source-signature-invalid", &|| {
            publish(&mirror, &key, CPE, &packages);
            let index = data.join("repomd.xml");
            let text = fs::read_to_string(&index).unwrap();
            fs::write(&index, text.replace("<revision>1", "<revision>2")).unwrap();
        }),
        ("source-wrong-release", &|| {
            publish(&mirror, &key, "cpe:/o:another:1", &packages)
        }),
        ("source-metadata-incomplete", &|| {
            publish(&mirror, &key, CPE, &packages);
            gzip("<metadata/>", &data.join("primary.xml.gz"));
        }),
        ("source-metadata-incomplete", &|| {
            publish(&mirror, &key, CPE, std::slice::from_ref(&damaged));
        }),
    ];
    for (code, change) in cases {
        change();
        assert_eq!(refresh().as_deref(), Some(code));
        assert_eq!(shell.found("search fedora-43:jq").len(), 1, "{code}");
    }
}

#[test]
fn a_list_can_use_sha512_and_nothing_weaker() {
    let (shell, key) = (Shell::new(), Key::new());
    let mirror = shell.mirror("leap");
    let strong = sha512(b"the package");
    let sha256 = Digest::of("jq 0 1.7.1 x86_64").to_string();
    let named = |kind: &str, digest: &str| {
        package("jq", 0, "1.7.1-2", "x86_64")
            .replace("\"sha256\"", &format!("{kind:?}"))
            .replace(&sha256, digest)
    };
    publish(&mirror, &key, CPE, &[named("sha512", &strong)]);
    let data = mirror.join("repodata");
    let index = fs::read_to_string(data.join("repomd.xml")).unwrap();
    let list = fs::read(data.join("primary.xml.gz")).unwrap();
    let indexed = |kind: &str, digest: &str| {
        index
            .replace("\"sha256\"", &format!("{kind:?}"))
            .replace(Digest::of(&list).as_str(), digest)
    };
    shell.configure(&[table("leap", &mirror, &key)]);
    shell.approve("leap");
    let refresh = || {
        let result = shell.json("sources refresh --source leap");
        codes(&result).first().map(|code| (*code).to_owned())
    };
    sign(&mirror, &key, &indexed("sha512", &sha512(&list)));
    assert_eq!(refresh(), None);
    let detail = shell.json("info leap:jq")["payload"]["package"].clone();
    // It has no SHA-256, so there is none. The record still has the other one.
    assert_eq!(detail["artifactSha256"], Value::Null);
    assert!(detail["raw"]["text"].as_str().unwrap().contains(&strong));

    for index in [
        indexed("sha512", &sha512(b"another list")),
        indexed("sha", &"0".repeat(40)),
    ] {
        sign(&mirror, &key, &index);
        assert_eq!(refresh().as_deref(), Some("source-metadata-incomplete"));
    }
    publish(&mirror, &key, CPE, &[named("sha", &"0".repeat(40))]);
    assert_eq!(refresh().as_deref(), Some("source-metadata-incomplete"));
}
