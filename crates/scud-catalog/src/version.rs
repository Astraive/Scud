//! The order of versions, by the rules of each package system. pacman's own is asked for by its
//! adapter. There is no order between versions of two systems, so nothing here offers one.

use std::{cmp::Ordering, iter::Peekable, str::Bytes};

use scud_core::Ecosystem;

/// `None` when one of them is no version of this ecosystem.
pub fn compare(ecosystem: Ecosystem, left: &str, right: &str) -> Option<Ordering> {
    match ecosystem {
        Ecosystem::Apt => compare_debian(left, right),
        Ecosystem::Rpm => compare_rpm(left, right),
    }
}

/// Compares two versions `[epoch:]upstream[-revision]` as `dpkg --compare-versions` does.
fn compare_debian(left: &str, right: &str) -> Option<Ordering> {
    let (left, right) = (Version::split(left)?, Version::split(right)?);
    Some(
        left.epoch
            .cmp(&right.epoch)
            .then_with(|| compare_part(left.upstream, right.upstream))
            .then_with(|| compare_part(left.revision, right.revision)),
    )
}

struct Version<'t> {
    epoch: u32,
    upstream: &'t str,
    revision: &'t str,
}

impl<'t> Version<'t> {
    fn split(text: &'t str) -> Option<Self> {
        let (epoch, rest) = match text.split_once(':') {
            Some((epoch, rest)) => {
                let digits = !epoch.is_empty() && epoch.bytes().all(|c| c.is_ascii_digit());
                // dpkg keeps the epoch in a signed integer.
                let epoch = epoch.parse().ok().filter(|n| *n <= i32::MAX as u32);
                (epoch.filter(|_| digits)?, rest)
            }
            None => (0, text),
        };
        // A missing revision is the same as `0`, which the comparison takes care of.
        let (upstream, revision) = rest.rsplit_once('-').unwrap_or((rest, "0"));
        let allowed = |more: &'static str| {
            move |c: char| c.is_ascii_alphanumeric() || ".+~".contains(c) || more.contains(c)
        };
        let valid = upstream.starts_with(|c: char| c.is_ascii_digit())
            && upstream.chars().all(allowed("-:"))
            && !revision.is_empty()
            && revision.chars().all(allowed(""));
        valid.then_some(Self {
            epoch,
            upstream,
            revision,
        })
    }
}

/// Text and numbers take turns. Text goes by the character order of Debian policy: `~` comes
/// before the end, and letters before everything else.
fn compare_part(left: &str, right: &str) -> Ordering {
    let (mut left, mut right) = (left.bytes().peekable(), right.bytes().peekable());
    while left.peek().is_some() || right.peek().is_some() {
        loop {
            let is_text =
                |part: &mut Peekable<Bytes>| part.peek().is_some_and(|byte| !byte.is_ascii_digit());
            if !is_text(&mut left) && !is_text(&mut right) {
                break;
            }
            let order = weight(&mut left).cmp(&weight(&mut right));
            if order.is_ne() {
                return order;
            }
        }
        let order = number(&mut left).cmp(&number(&mut right));
        if order.is_ne() {
            return order;
        }
    }
    Ordering::Equal
}

/// Takes the next character, unless it begins a number. A number and the end weigh the same.
fn weight(part: &mut Peekable<Bytes>) -> i32 {
    match part.next_if(|byte| !byte.is_ascii_digit()) {
        None => 0,
        Some(b'~') => -1,
        Some(byte) if byte.is_ascii_alphabetic() => byte.into(),
        Some(byte) => i32::from(byte) + 256,
    }
}

/// Takes the next number, of any length: first its length without zeros in front counts, and
/// then its digits. A missing number is zero.
fn number(part: &mut Peekable<Bytes>) -> (usize, Vec<u8>) {
    while part.next_if_eq(&b'0').is_some() {}
    let mut digits = Vec::new();
    while let Some(digit) = part.next_if(u8::is_ascii_digit) {
        digits.push(digit);
    }
    (digits.len(), digits)
}

/// Compares two versions `[epoch:]version[-release]` as RPM does. Like RPM, it leaves out the
/// release when one of them has none.
fn compare_rpm(left: &str, right: &str) -> Option<Ordering> {
    let split = |text: &str| {
        let (epoch, rest) = match text.split_once(':') {
            Some((epoch, rest)) => (epoch.parse::<u32>().ok()?, rest.to_owned()),
            None => (0, text.to_owned()),
        };
        let (version, release) = match rest.split_once('-') {
            Some((version, release)) => (version.to_owned(), Some(release.to_owned())),
            None => (rest, None),
        };
        let valid = |part: &String| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._+~^".contains(c))
        };
        (valid(&version) && release.as_ref().is_none_or(valid)).then_some((epoch, version, release))
    };
    let (left, right) = (split(left)?, split(right)?);
    let release = match (&left.2, &right.2) {
        (Some(left), Some(right)) => compare_rpm_part(left, right),
        _ => Ordering::Equal,
    };
    Some(
        left.0
            .cmp(&right.0)
            .then_with(|| compare_rpm_part(&left.1, &right.1))
            .then(release),
    )
}

/// `rpmvercmp`: runs of digits and runs of letters are compared one after the other, and what is
/// neither only separates them. `~` comes before the end, and `^` after it but before the rest.
fn compare_rpm_part(left: &str, right: &str) -> Ordering {
    let separates = |c: char| !c.is_ascii_alphanumeric() && c != '~' && c != '^';
    let (mut left, mut right) = (left, right);
    if left == right {
        return Ordering::Equal;
    }
    loop {
        left = left.trim_start_matches(separates);
        right = right.trim_start_matches(separates);
        match (left.strip_prefix('~'), right.strip_prefix('~')) {
            (Some(rest), Some(other)) => {
                (left, right) = (rest, other);
                continue;
            }
            (Some(_), None) => return Ordering::Less,
            (None, Some(_)) => return Ordering::Greater,
            (None, None) => {}
        }
        match (left.strip_prefix('^'), right.strip_prefix('^')) {
            (Some(rest), Some(other)) => {
                (left, right) = (rest, other);
                continue;
            }
            (Some(_), None) if right.is_empty() => return Ordering::Greater,
            (Some(_), None) => return Ordering::Less,
            (None, Some(_)) if left.is_empty() => return Ordering::Less,
            (None, Some(_)) => return Ordering::Greater,
            (None, None) => {}
        }
        if left.is_empty() || right.is_empty() {
            // Whichever has something left is newer.
            return left.len().min(1).cmp(&right.len().min(1));
        }
        let numeric = left.starts_with(|c: char| c.is_ascii_digit());
        let run = |text: &str| {
            let is_in_run = |c: char| {
                if numeric {
                    c.is_ascii_digit()
                } else {
                    c.is_ascii_alphabetic()
                }
            };
            text.find(|c| !is_in_run(c)).unwrap_or(text.len())
        };
        let (left_run, right_run) = (run(left), run(right));
        if right_run == 0 {
            // A number is newer than letters.
            return if numeric {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }
        let (one, other) = (&left[..left_run], &right[..right_run]);
        let order = if numeric {
            let (one, other) = (one.trim_start_matches('0'), other.trim_start_matches('0'));
            one.len().cmp(&other.len()).then_with(|| one.cmp(other))
        } else {
            one.cmp(other)
        };
        if order.is_ne() {
            return order;
        }
        (left, right) = (&left[left_run..], &right[right_run..]);
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    const PAIRS: [(&str, &str); 22] = [
        // Another order than that of the text.
        ("1.9-1", "1.10-1"),
        ("1:1.0-1", "2.0-1"),
        ("1.0~rc1-1", "1.0-1"),
        ("1.0~~", "1.0~"),
        ("1.0-1~bpo12+1", "1.0-1"),
        ("1.0+dfsg-1", "1.0-1"),
        ("1.0a", "1.0+"),
        ("1.0Z", "1.0a"),
        ("1.7.1-3ubuntu0.24.04.1", "1.7.1-3build1"),
        ("1.7.1-3ubuntu0.24.04.1", "1.7.1-3ubuntu0.24.4.1"),
        ("6.8.0-51.52", "6.8.0-100.100"),
        ("2024.09.01", "2024.9.1"),
        // The same in another spelling.
        ("0:1.0-1", "1.0-1"),
        ("1.0", "1.0-0"),
        ("1.0", "1.0-"),
        ("01.0-1", "1.0-1"),
        ("1.0-0a", "1.0-a"),
        ("1-2-3", "1-2"),
        ("99999999999999999999999.1", "99999999999999999999998.2"),
        ("1:2:3-1", "1:2-1"),
        ("1.0.", "1.0"),
        ("1.0-1.", "1.0-1.0"),
    ];

    /// Asks the real dpkg, which every Debian and Ubuntu system has.
    #[test]
    fn the_order_is_that_of_dpkg() {
        let dpkg = |left: &str, relation: &str, right: &str| {
            let mut command = Command::new("dpkg");
            command.args(["--compare-versions", left, relation, right]);
            command.output().unwrap().status.success()
        };
        for (left, right) in PAIRS {
            for (left, right) in [(left, right), (right, left), (left, left)] {
                let Some(order) = compare_debian(left, right) else {
                    // dpkg only warns about an empty revision.
                    assert!(left.ends_with('-') || right.ends_with('-'));
                    continue;
                };
                let expected = [
                    ("lt", Ordering::Less),
                    ("eq", Ordering::Equal),
                    ("gt", Ordering::Greater),
                ];
                let found = expected
                    .iter()
                    .find(|(relation, _)| dpkg(left, relation, right));
                assert_eq!(Some(order), found.map(|(_, o)| *o), "{left} {right}");
            }
        }
    }

    /// Asks the real RPM. Its order between a version with and one without `^` or `~` differs from
    /// Debian's.
    #[test]
    fn the_order_is_that_of_rpm() {
        let pairs = [
            ("1.9", "1.10"),
            ("1.0~rc1", "1.0"),
            ("1.0^git1", "1.0"),
            ("1.0^git1", "1.0.1"),
            ("1.0^git1", "1.0^git2"),
            ("1.0~rc1^git1", "1.0~rc1"),
            ("1.0a", "1.0"),
            ("1.0a", "1.0.1"),
            ("1.0.a", "1.0.1"),
            ("2.0.1a", "2.0.1"),
            ("5.5p1", "5.5p10"),
            ("xyz10", "xyz10.1"),
            ("1_0", "1.0"),
            ("1.0010", "1.9"),
            ("1.05", "1.5"),
            ("1..0", "1.0"),
            ("99999999999999999999999", "99999999999999999999998"),
            ("20101121", "20101122"),
            ("a", "1"),
            ("B", "a"),
        ];
        let rpm = |left: &str, right: &str| {
            let script = format!("%{{lua: print(rpm.vercmp('{left}', '{right}'))}}");
            let output = Command::new("rpm").args(["--eval", &script]).output();
            let text = String::from_utf8(output.expect("rpm is installed").stdout).unwrap();
            text.trim().parse::<i32>().unwrap().cmp(&0)
        };
        for (left, right) in pairs {
            for (left, right) in [(left, right), (right, left), (left, left)] {
                assert_eq!(
                    compare_rpm(left, right),
                    Some(rpm(left, right)),
                    "{left} {right}"
                );
            }
        }
        // The epoch is first, the release last, and a missing release fits every one.
        for (left, right, order) in [
            ("1:1.0-1", "2.0-1", Ordering::Greater),
            ("0:1.0-1", "1.0-1", Ordering::Equal),
            ("1.0-2.fc41", "1.0-10.fc41", Ordering::Less),
            ("1.0", "1.0-10.fc41", Ordering::Equal),
        ] {
            assert_eq!(compare_rpm(left, right), Some(order), "{left} {right}");
        }
        for text in ["", "a:1", "1-", "1-2-3", "1 2", "-1"] {
            assert_eq!(compare_rpm(text, "1"), None, "{text}");
        }
    }

    /// The same two texts can be in another order in another package system.
    #[test]
    fn each_ecosystem_has_its_own_order() {
        let (left, right) = ("1.0a", "1.0+");
        assert_eq!(compare(Ecosystem::Apt, left, right), Some(Ordering::Less));
        assert_eq!(
            compare(Ecosystem::Rpm, left, right),
            Some(Ordering::Greater)
        );
    }

    #[test]
    fn what_is_no_debian_version_has_no_order() {
        for text in ["", "a", ":1", "x:1", "1_2", "1 2", "1-", "4294967296:1"] {
            assert_eq!(compare_debian(text, "1"), None, "{text}");
        }
    }
}
