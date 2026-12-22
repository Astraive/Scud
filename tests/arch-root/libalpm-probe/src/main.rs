//! Prints what the libalpm binding does with the package lists named as arguments. It never
//! commits a transaction.

use std::{path::Path, time::Instant};

use alpm::{Alpm, Error, PrepareData, SigLevel, TransFlag};

const DATABASE: &str = "/var/lib/pacman";

fn open(lists: &[String]) -> Alpm {
    let handle = Alpm::new("/", DATABASE).unwrap();
    for list in lists {
        handle
            .register_syncdb(list.as_str(), SigLevel::NONE)
            .unwrap();
    }
    handle
}

fn add(handle: &Alpm, name: &str) -> Result<(), Error> {
    let package = handle
        .syncdbs()
        .iter()
        .find_map(|list| list.pkg(name).ok())
        .ok_or(Error::PkgNotFound)?;
    handle.trans_add_pkg(package).map_err(|error| error.error)
}

fn locked() -> bool {
    Path::new(DATABASE).join("db.lck").exists()
}

/// Prepares one change, prints the outcome and drops it.
fn preview(lists: &[String], flags: TransFlag, change: impl FnOnce(&Alpm) -> Result<(), Error>) {
    let mut handle = open(lists);
    match handle.trans_init(flags) {
        Ok(()) => println!("  init: ok, db.lck exists: {}", locked()),
        Err(error) => return println!("  init: {error:?} ({error})"),
    }
    println!("  change: {:?}", change(&handle));
    match handle.trans_prepare() {
        Ok(()) => println!("  prepare: ok"),
        Err(failure) => {
            println!("  prepare: {:?}", failure.error());
            if let Some(PrepareData::ConflictingDeps(conflicts)) = failure.data() {
                for conflict in conflicts {
                    println!(
                        "  conflict: {} with {}",
                        conflict.package1().name(),
                        conflict.package2().name()
                    );
                }
            }
        }
    }
    for package in handle.trans_add() {
        println!(
            "  add: {} {} size={} sha256={:?}",
            package.name(),
            package.version(),
            package.size(),
            package.sha256sum().map(str::len)
        );
    }
    for package in handle.trans_remove() {
        println!("  remove: {} {}", package.name(), package.version());
    }
    println!("  release: {:?}, db.lck exists: {}", handle.trans_release(), locked());
}

fn main() {
    let lists: Vec<_> = std::env::args().skip(1).collect();
    println!("libalpm {}", alpm::version());

    let started = Instant::now();
    let handle = open(&lists);
    let found: Vec<_> = handle
        .syncdbs()
        .iter()
        .flat_map(|list| list.search(["jq"].iter()).unwrap())
        .map(|package| package.name().to_owned())
        .collect();
    println!("search jq: {} matches in {:?}", found.len(), started.elapsed());
    let package = handle
        .syncdbs()
        .iter()
        .find_map(|list| list.pkg("jq").ok())
        .unwrap();
    println!(
        "jq: {} {:?} size={} isize={}",
        package.version(),
        package.arch(),
        package.size(),
        package.isize()
    );
    let started = Instant::now();
    let installed = handle.localdb().pkgs().iter().count();
    println!("installed: {installed} in {:?}", started.elapsed());
    match handle.localdb().pkg("jq") {
        Ok(package) => println!("jq reason: {:?}", package.reason()),
        Err(error) => println!("jq: {error:?}"),
    }
    println!("unknown package: {:?}", handle.localdb().pkg("absent").err());
    handle.release().unwrap();

    println!("add tree without a lock");
    preview(&lists, TransFlag::NO_LOCK, |handle| add(handle, "tree"));
    println!("remove jq with unneeded dependencies, without a lock");
    preview(
        &lists,
        TransFlag::NO_LOCK | TransFlag::RECURSE,
        |handle| {
            let package = handle.localdb().pkg("jq")?;
            handle.trans_remove_pkg(package)
        },
    );
    println!("add a package that conflicts with an installed one");
    preview(&lists, TransFlag::NO_LOCK, |handle| {
        add(handle, "scud-rival")
    });
    println!("add tree with the lock");
    preview(&lists, TransFlag::NONE, |handle| add(handle, "tree"));

    println!("a second transaction while the lock is held");
    let holder = open(&lists);
    println!("  holder: {:?}", holder.trans_init(TransFlag::NONE));
    println!(
        "  second: {:?}",
        open(&lists).trans_init(TransFlag::NONE).err()
    );
    // Dropping a handle releases the library handle, so nothing may outlive it.
    drop(holder);
    println!("  db.lck exists after the holder was dropped: {}", locked());
}
