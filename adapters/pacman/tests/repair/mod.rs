//! What a repair does after every moment at which pacman can stop. Here pacman is a stand-in, so
//! the moments are written down. `tests/arch-root/faults.py` makes them with the real one.

use std::collections::BTreeMap;

use super::*;

/// The packages before the first operation, all of version 1. Only `z` is a dependency.
const BEFORE: &str = "a c old z";
/// When Scud has looked at the outcome of each operation.
const OBSERVED: &str = "2026-12-22T12:00:00Z";

/// `a:1>2` for an upgrade, `new:->2` for a new package, `old:1>-` for one that is gone.
type Changes = &'static str;

struct Row {
    /// Where pacman stopped.
    point: &'static str,
    /// What was asked for, and what the look afterwards found.
    open: &'static [(&'static str, Changes)],
    /// What somebody has changed later.
    since: Changes,
    log: &'static str,
    /// Some that no repository has.
    withdrawn: &'static str,
    /// What pacman is asked for, with the reason of what was not there.
    asks: &'static str,
    /// The operations that this does not finish, counted from 1.
    left_open: &'static str,
    /// The packages that the blockers are about.
    blocked: &'static str,
}

const ROW: Row = Row {
    point: "",
    open: &[],
    since: "",
    log: "",
    withdrawn: "",
    asks: "",
    left_open: "",
    blocked: "",
};

const NEW: &str = "old:1>- a:1>2 lib:->2 new:->2";
const HALF: &str = "old:1>- a:1>2 lib:->2";

const ROWS: &[Row] = &[
    // An update in which `new` takes the place of `old`, and `a` needs the new package `lib`.
    Row {
        point: "a hook before the first package of an update, or a script of `old`",
        open: &[("update", "")],
        asks: "a new=explicit z",
        ..ROW
    },
    Row {
        point: "between the removal of the old packages and the first new one",
        open: &[("update", "old:1>-")],
        asks: "a new=explicit z",
        ..ROW
    },
    Row {
        point: "a script of `a`, before the turn of `new`",
        open: &[("update", HALF)],
        asks: "a lib new=explicit z",
        ..ROW
    },
    Row {
        point: "a script of `new`",
        open: &[("update", NEW)],
        asks: "a lib new z",
        ..ROW
    },
    Row {
        point: "a hook after the last package of an update",
        open: &[("update", "old:1>- a:1>2 lib:->2 new:->2 z:1>2")],
        asks: "a lib new z",
        ..ROW
    },
    Row {
        point: "between the old record of a package and its new one",
        open: &[("update", "old:1>- a:1>-")],
        asks: "a=explicit new=explicit z",
        ..ROW
    },
    Row {
        point: "the same, for a dependency",
        open: &[("update", "old:1>- a:1>2 lib:->2 new:->2 z:1>-")],
        asks: "a lib new z=dependency",
        ..ROW
    },
    // An installation of `x`, which needs `dep`.
    Row {
        point: "before the first package of an installation",
        open: &[("install x", "")],
        asks: "x=explicit",
        ..ROW
    },
    Row {
        point: "between its two packages",
        open: &[("install x", "dep:->2")],
        asks: "dep x=explicit",
        ..ROW
    },
    Row {
        point: "a script of the last package, or a hook after it",
        open: &[("install x", "dep:->2 x:->2")],
        asks: "dep x",
        ..ROW
    },
    // A removal.
    Row {
        point: "a hook before a removal, or a script of the package",
        open: &[("remove c", "")],
        asks: "c",
        ..ROW
    },
    Row {
        point: "a hook after a removal",
        open: &[("remove c", "c:1>-")],
        blocked: "c",
        ..ROW
    },
    // Two that are open.
    Row {
        point: "an update, and a hook after a removal",
        open: &[("update", HALF), ("remove c", "c:1>-")],
        asks: "a lib new=explicit z",
        left_open: "2",
        ..ROW
    },
    Row {
        point: "a hook after a removal, and an update",
        open: &[("remove c", "c:1>-"), ("update", HALF)],
        asks: "a lib new=explicit z",
        left_open: "1",
        ..ROW
    },
    Row {
        point: "a hook after a removal, and an installation",
        open: &[("remove c", "c:1>-"), ("install x", "")],
        asks: "x=explicit",
        left_open: "1",
        ..ROW
    },
    Row {
        point: "an update, and a script of a removal",
        open: &[("update", "old:1>-"), ("remove c", "")],
        asks: "a c new=explicit z",
        ..ROW
    },
    Row {
        point: "an update, and a hook after the removal of one of its packages",
        open: &[("update", HALF), ("remove a", "a:2>-")],
        asks: "lib new=explicit z",
        left_open: "2",
        ..ROW
    },
    Row {
        point: "a hook after a removal, and the installation of the same package",
        open: &[("remove c", "c:1>-"), ("install c", "")],
        asks: "c=explicit",
        ..ROW
    },
    Row {
        point: "two removals",
        open: &[("remove c", "c:1>-"), ("remove a", "a:1>-")],
        blocked: "a, c",
        ..ROW
    },
    Row {
        point: "an update, and its repair before the turn of `new`",
        open: &[("update", HALF), ("repair a new", "")],
        asks: "a lib new=explicit z",
        ..ROW
    },
    Row {
        point: "an update, and its repair after the turn of `new`",
        open: &[("update", HALF), ("repair a new", "new:->2")],
        asks: "a lib new z",
        ..ROW
    },
    // Somebody has removed a package since, and pacman's log says nothing.
    Row {
        point: "`a` was there when the update stopped",
        open: &[("update", HALF)],
        since: "a:2>-",
        asks: "lib new=explicit z",
        ..ROW
    },
    Row {
        point: "`z` was there too, and its turn had not come",
        open: &[("update", HALF)],
        since: "z:1>-",
        asks: "a lib new=explicit",
        ..ROW
    },
    Row {
        point: "`new` was there",
        open: &[("update", NEW)],
        since: "new:2>-",
        asks: "a lib z",
        ..ROW
    },
    Row {
        point: "`new` was there after the repair",
        open: &[("update", HALF), ("repair a new", "new:->2")],
        since: "new:2>-",
        asks: "a lib z",
        ..ROW
    },
    Row {
        point: "`c` was still there when its removal stopped",
        open: &[("remove c", "")],
        since: "c:1>-",
        ..ROW
    },
    Row {
        point: "`old` was still there when the update stopped, so nothing has to take its place",
        open: &[("update", "")],
        since: "old:1>-",
        asks: "a z",
        ..ROW
    },
    // What pacman's log says about the time after that.
    Row {
        point: "a removal, and `c` was installed and removed since",
        open: &[("remove c", "c:1>-")],
        log: "[2026-12-22T11:50:00+0000] [PACMAN] Running 'pacman --config /tmp/scud-1-x/c -R c'\n\
              [2026-12-22T11:50:00+0000] [ALPM] transaction started\n\
              [2026-12-22T11:50:00+0000] [ALPM] removed c (1-1)\n\
              [2026-12-22T11:50:00+0000] [ALPM] transaction completed\n\
              [2026-12-22T13:00:00+0000] [PACMAN] Running 'pacman -S c'\n\
              [2026-12-22T13:00:00+0000] [ALPM] transaction started\n\
              [2026-12-22T13:00:00+0000] [ALPM] installed c (2-1)\n\
              [2026-12-22T13:00:00+0000] [ALPM] transaction completed\n",
        ..ROW
    },
    Row {
        point: "the same without the beginning of the log",
        open: &[("remove c", "c:1>-")],
        log: "[2026-12-22T13:30:00+0100] [ALPM] transaction started\n\
              [2026-12-22T13:30:00+0100] [ALPM] installed c (2-1)\n\
              [2026-12-22T13:30:00+0100] [ALPM] transaction completed\n",
        ..ROW
    },
    Row {
        point: "without its beginning, and before Scud looked",
        open: &[("remove c", "c:1>-")],
        log: "[2026-12-22T12:30:00+0100] [ALPM] transaction started\n\
              [2026-12-22T12:30:00+0100] [ALPM] removed c (1-1)\n\
              [2026-12-22T12:30:00+0100] [ALPM] transaction completed\n\
              [once] [ALPM] transaction started\n\
              [once] [ALPM] removed c (1-1)\n\
              [once] [ALPM] transaction completed\n",
        blocked: "c",
        ..ROW
    },
    Row {
        point: "a removal without a log, and `c` is installed again",
        open: &[("remove c", "c:1>-")],
        since: "c:->1",
        asks: "c",
        ..ROW
    },
    Row {
        point: "scripts and a command line print what looks like the end",
        open: &[("update", HALF)],
        log: "[2026-12-22T11:50:00+0000] [PACMAN] Running 'pacman --config /tmp/scud-1-x/c -Syyu'\n\
              [2026-12-22T13:00:00+0000] [PACMAN] Running 'pacman -U /x [ALPM] transaction started'\n\
              [2026-12-22T13:00:00+0000] [ALPM-SCRIPTLET] [x] [ALPM] transaction started\n\
              [2026-12-22T13:00:00+0000] [ALPM-SCRIPTLET] [x] [ALPM] installed a (2-1)\n\
              [2026-12-22T13:00:00+0000] [ALPM-SCRIPTLET]  [ALPM] transaction completed\n\
              [2026-12-22T13:00:00+0000] [ALPM-SCRIPTLET] transaction started\n\
              [2026-12-22T13:00:00+0000] [ALPM-SCRIPTLET] installed a (2-1)\n\
              [2026-12-22T13:00:00+0000] [ALPM-SCRIPTLET] transaction completed\n\
              [2026-12-22T13:00:00+0000] [ALPM] \n[] [] \n[\n] [ALPM] installed a (2-1)\n",
        asks: "a lib new=explicit z",
        ..ROW
    },
    Row {
        point: "somebody has put `old` back",
        open: &[("update", HALF)],
        since: "old:->1",
        log: "[2026-12-22T13:00:00+0000] [ALPM] transaction started\n\
              [2026-12-22T13:00:00+0000] [ALPM] installed old (1-1)\n\
              [2026-12-22T13:00:00+0000] [ALPM] transaction completed\n",
        asks: "a lib z",
        ..ROW
    },
    // What the repositories do not have any more.
    Row {
        point: "`old` may be half removed, and nothing takes its place now",
        open: &[("update", "")],
        withdrawn: "new",
        asks: "a old z",
        ..ROW
    },
    Row {
        point: "`old` is gone, and nothing takes its place now",
        open: &[("update", "old:1>-")],
        withdrawn: "new",
        asks: "a z",
        blocked: "new",
        ..ROW
    },
];

/// The packages of the last operations, or of now.
type Installed = BTreeMap<String, InstalledPackage>;

fn package(name: &str, version: &str) -> InstalledPackage {
    InstalledPackage {
        name: name.to_owned(),
        arch: "x86_64".to_owned(),
        version_raw: format!("{version}-1"),
        reason: InstallReason::of_new(name != "z"),
        incomplete: None,
    }
}

fn change(installed: &mut Installed, changes: Changes) -> Vec<Difference> {
    let changes = changes.split_whitespace().map(|change| {
        let (name, versions) = change.split_once(':').unwrap();
        let (before, after) = versions.split_once('>').unwrap();
        let known = installed.get(name).map(|one| one.version_raw.as_str());
        let own = (before != "-").then(|| format!("{before}-1"));
        assert_eq!(known, own.as_deref(), "{change}");
        let after = (after != "-").then(|| package(name, after));
        let before = match &after {
            Some(after) => installed.insert(name.to_owned(), after.clone()),
            None => installed.remove(name),
        };
        Difference { before, after }
    });
    changes.collect()
}

/// The plan of a request, as the adapter makes it.
fn actions(request: &str, installed: &Installed) -> Vec<Action> {
    let action = |name: &str, cause: ActionCause| {
        let before = installed.get(name).map(|one| one.version_raw.clone());
        let is_removal =
            matches!(cause, ActionCause::ReplacedBy { .. }) || request == format!("remove {name}");
        Action {
            effect: match &before {
                _ if is_removal => Effect::Remove,
                Some(version) if version == "2-1" => Effect::Reinstall,
                Some(_) => Effect::Upgrade,
                None => Effect::Install,
            },
            name: name.to_owned(),
            arch: "x86_64".to_owned(),
            before_version_raw: before,
            after_version_raw: (!is_removal).then(|| "2-1".to_owned()),
            reason: match cause {
                ActionCause::Dependency => InstallReason::Dependency,
                _ => InstallReason::of_new(name != "z"),
            },
            cause,
            artifact: None,
        }
    };
    let (kind, names) = request.split_once(' ').unwrap_or((request, ""));
    match kind {
        "update" => vec![
            action(
                "old",
                ActionCause::ReplacedBy {
                    name: "new".to_owned(),
                },
            ),
            action("lib", ActionCause::Dependency),
            action("a", ActionCause::Update),
            action("new", ActionCause::Update),
            action("z", ActionCause::Update),
        ],
        "repair" => names
            .split(' ')
            .map(|name| action(name, ActionCause::Repair))
            .collect(),
        "install" if names == "x" => vec![
            action("dep", ActionCause::Dependency),
            action(names, ActionCause::Requested),
        ],
        _ => vec![action(names, ActionCause::Requested)],
    }
}

/// The open operations, and the packages that are installed now.
fn open(row: &Row, plan: &Plan) -> (Vec<Receipt>, Installed) {
    let before = BEFORE
        .split(' ')
        .map(|name| (name.to_owned(), package(name, "1")));
    let mut installed: Installed = before.collect();
    let receipts = row
        .open
        .iter()
        .enumerate()
        .map(|(index, (request, changes))| {
            let mut receipt = half_an_update(plan);
            receipt.operation_id = Some((index + 1).to_string());
            receipt.plan.change = match request.split(' ').next().unwrap() {
                "install" => ChangeRequest::Install,
                "remove" => ChangeRequest::Remove,
                "repair" => ChangeRequest::Repair,
                _ => ChangeRequest::Update,
            };
            receipt.plan.proposal.actions = actions(request, &installed);
            let outcome = receipt.outcome.as_mut().unwrap();
            outcome.observed_at = Timestamp::with_offset(&OBSERVED.replace('Z', "+0000")).unwrap();
            outcome.changes = change(&mut installed, changes);
            receipt
        });
    let receipts = receipts.collect();
    change(&mut installed, row.since);
    (receipts, installed)
}

#[test]
fn a_repair_leaves_nothing_out_wherever_pacman_stopped() {
    for row in ROWS {
        let replies = installation();
        let plan = replies.plan(ChangeRequest::Install).unwrap();
        let (receipts, installed) = open(row, &plan);

        fs::remove_dir_all(replies.directory.path().join("local/glibc-2.42-1")).unwrap();
        let mut records = Vec::new();
        for one in installed.values() {
            let record = format!("local/{}-{}", one.name, one.version_raw);
            fs::create_dir_all(replies.directory.path().join(&record)).unwrap();
            replies.set(&format!("{record}/desc"), "%NAME%");
            let text = JQ
                .replace("jq", &one.name)
                .replace("1.8.1-1", &one.version_raw);
            let reason = match one.reason {
                InstallReason::Dependency => "Installed as a dependency for another package",
                _ => "Explicitly installed",
            };
            records.push(text.replace("Explicitly installed", reason));
        }
        replies.set("-Qi.out", &records.join("\n"));
        replies.set("pacman.log", row.log);
        let offered = "a c dep lib new old x z".split(' ');
        let offered = offered.filter(|name| !row.withdrawn.contains(name));
        replies.set("-Slq.out", &offered.collect::<Vec<_>>().join("\n"));
        let asked = row.asks.split_whitespace();
        let asked: Vec<_> = asked
            .map(|one| one.split_once('=').unwrap_or((one, "")))
            .collect();
        let listed: Vec<_> = asked
            .iter()
            .map(|(name, _)| format!("{name}-2-1"))
            .collect();
        let listed = format!("Packages ({}) {}\n\n", listed.len(), listed.join("  "));
        replies.set("-Su.out", &listed);
        replies.set("-Su.ask", PROCEED);
        let digest = "a".repeat(64);
        let files = asked
            .iter()
            .map(|(name, _)| format!("core\t{name}\t2-1\tx86_64\t{name}.pkg\t{digest}\t0\n"));
        replies.set("-Sup.out", &files.collect::<String>());

        let point = format!("{}: {:?}", row.point, row.open);
        let repair = replies.ask(|router| router.prepare_repair(receipts.clone(), &mut |_| {}));
        let proposal = repair
            .unwrap_or_else(|error| panic!("{point}: {error}"))
            .proposal;
        let queries = replies.read("queries");
        let request = queries.lines().find_map(|line| line.split_once(" -Su -- "));
        let names: Vec<_> = asked.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            request.map_or("", |(_, names)| names),
            names.join(" "),
            "{point}"
        );
        for (name, reason) in &asked {
            let action = proposal
                .actions
                .iter()
                .find(|action| action.name == *name)
                .unwrap();
            assert_eq!(action.cause, ActionCause::Repair, "{point}: {name}");
            if !reason.is_empty() {
                let found = (action.effect, action.reason.to_string());
                assert_eq!(
                    found,
                    (Effect::Install, (*reason).to_owned()),
                    "{point}: {name}"
                );
            }
        }
        assert_eq!(proposal.left_open.join(" "), row.left_open, "{point}");
        let blocked = proposal.blockers.iter().map(|blocker| {
            assert_eq!(blocker.code, BlockerCode::Incomplete, "{point}");
            let message = &blocker.message;
            let end = [" was ", " were ", " is "].map(|verb| message.find(verb));
            &message[..end.into_iter().flatten().min().unwrap()]
        });
        assert_eq!(
            blocked.collect::<Vec<_>>().join(" "),
            row.blocked,
            "{point}"
        );
        let is_done = row.asks.is_empty() && row.blocked.is_empty();
        assert_eq!(proposal.nothing_to_do, is_done, "{point}");
        // The reason is in the plan, once, with what ends it.
        let said = proposal
            .remarks
            .iter()
            .filter(|remark| remark.contains("stays open: "));
        assert_eq!(
            said.count(),
            usize::from(!row.left_open.is_empty()),
            "{point}"
        );
    }
}
