//! Shows the windows of one program of a root on the X11 screen of whoever started it.
//!
//! The root itself never has the screen. While the program runs, this process answers on a socket
//! in the root and passes everything on to the X server. The user's permission for that server is
//! added here on the way, so it is never in the root, and nothing leads to the screen once the
//! program has ended.

use std::{
    fmt, fs,
    io::{self, ErrorKind, IoSlice, IoSliceMut, Read, Write},
    mem::MaybeUninit,
    net::Shutdown,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use rustix::{
    fs::{AtFlags, unlinkat},
    io::Errno,
    net::{
        RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
        SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
    },
};
use scud_core::EnvironmentError;

use crate::{Result, random_digits};

/// The one kind of permission that X servers of a desktop hand out as a file.
const COOKIE: &[u8] = b"MIT-MAGIC-COOKIE-1";

/// For which machine an entry of that file is: this one by its name, or any.
const THIS_MACHINE: u16 = 256;
const ANY_MACHINE: u16 = 0xffff;

/// The most open files that the kernel passes on with one message.
const FILES: usize = 253;

/// The user's screen, and the permission to use it.
#[derive(Clone, PartialEq, Eq)]
pub struct Display {
    /// The socket of the X server.
    server: PathBuf,
    /// What follows the number in `DISPLAY`, such as `.0`.
    screen: String,
    cookie: Option<Vec<u8>>,
}

impl fmt::Debug for Display {
    /// Without the permission.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("Display");
        shown.field("server", &self.server).finish_non_exhaustive()
    }
}

impl Display {
    /// The screen that `DISPLAY` names, if an X server of this machine answers there. `sockets` is
    /// where such servers have their sockets, and `grants` the file that `XAUTHORITY` names.
    pub fn find(name: Option<&str>, sockets: &Path, grants: Option<&Path>) -> Result<Self> {
        let refused = |reason: String| EnvironmentError::DisplayUnavailable(reason);
        let name = name.filter(|name| !name.is_empty());
        let name = name.ok_or_else(|| refused("DISPLAY is not set".to_owned()))?;
        let is_number =
            |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        let place = name.strip_prefix("unix").unwrap_or(name).strip_prefix(':');
        let place = place.map(|place| match place.find('.') {
            Some(dot) => place.split_at(dot),
            None => (place, ""),
        });
        let (number, screen) = place
            .filter(|(number, screen)| {
                is_number(number) && (screen.is_empty() || is_number(&screen[1..]))
            })
            .ok_or_else(|| refused(format!("`{name}` is no X11 screen of this machine")))?;
        let server = sockets.join(format!("X{number}"));
        UnixStream::connect(&server).map_err(|error| {
            refused(format!(
                "no X server answers at {}: {}",
                server.display(),
                error.kind()
            ))
        })?;
        // Without a cookie the server can still know the user by the number of the account.
        let grants = grants.and_then(|path| fs::read(path).ok());
        let machine = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        Ok(Self {
            server,
            screen: screen.to_owned(),
            cookie: grants.and_then(|file| cookie(&file, number, machine.trim_end())),
        })
    }
}

/// The cookie for one server in a file of `xauth`. Each entry has the kind of address, and then
/// the address, the server's number, the kind of permission and the permission, each with its
/// length before it.
fn cookie(file: &[u8], number: &str, machine: &str) -> Option<Vec<u8>> {
    fn short(rest: &mut &[u8]) -> Option<u16> {
        let (found, left) = rest.split_first_chunk()?;
        *rest = left;
        Some(u16::from_be_bytes(*found))
    }
    fn field<'f>(rest: &mut &'f [u8]) -> Option<&'f [u8]> {
        let length = short(rest)?;
        let (found, left) = rest.split_at_checked(length.into())?;
        *rest = left;
        Some(found)
    }
    let mut rest = file;
    loop {
        let family = short(&mut rest)?;
        let [address, server, kind, secret] = [
            field(&mut rest)?,
            field(&mut rest)?,
            field(&mut rest)?,
            field(&mut rest)?,
        ];
        let is_here =
            family == ANY_MACHINE || (family == THIS_MACHINE && address == machine.as_bytes());
        if is_here && (server.is_empty() || server == number.as_bytes()) && kind == COOKIE {
            return Some(secret.to_owned());
        }
    }
}

/// A socket in a root that leads to the user's screen, as long as this lives.
pub(crate) struct Window {
    directory: OwnedFd,
    file: String,
    /// What the program gets as `DISPLAY`.
    pub name: String,
}

impl Window {
    /// Answers in this directory, which is the one that every X11 program of the root looks in.
    pub fn open(display: &Display, directory: OwnedFd) -> Result<Self> {
        let failed = |error: io::Error| {
            let reason = format!("its socket cannot be made in the root: {error}");
            EnvironmentError::DisplayUnavailable(reason)
        };
        // Every start has a number of its own, far above those that an X server takes.
        let digits = random_digits()?;
        let number = 1000 + u32::from_str_radix(&digits[..4], 16).unwrap_or_default() % 50_000;
        let file = format!("X{number}");
        let path = format!("/proc/self/fd/{}/{file}", directory.as_raw_fd());
        let listener = UnixListener::bind(&path).map_err(failed)?;
        let window = Self {
            directory,
            file,
            name: format!(":{number}{}", display.screen),
        };
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(failed)?;
        let display = display.clone();
        thread::spawn(move || {
            for client in listener.incoming() {
                let Ok(client) = client else {
                    // Such as too many open files, which can be over a moment later.
                    thread::sleep(Duration::from_millis(100));
                    continue;
                };
                let display = display.clone();
                thread::spawn(move || serve(&client, &display));
            }
        });
        Ok(window)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = unlinkat(&self.directory, &self.file, AtFlags::empty());
    }
}

/// One connection of the program, until one side ends it.
fn serve(client: &UnixStream, display: &Display) -> io::Result<()> {
    let server = UnixStream::connect(&display.server)?;
    greet(client, &server, display.cookie.as_deref())?;
    thread::scope(|scope| {
        scope.spawn(|| pass(client, &server));
        pass(&server, client);
    });
    Ok(())
}

/// Passes on the first message of a client, with the user's permission in the place of its own.
fn greet(
    mut client: &UnixStream,
    mut server: &UnixStream,
    cookie: Option<&[u8]>,
) -> io::Result<()> {
    // The order of bytes, the version of the protocol in two numbers, and how long the kind of
    // permission and the permission after them are.
    let mut greeting = [0; 12];
    client.read_exact(&mut greeting)?;
    let is_big = match greeting[0] {
        b'B' => true,
        b'l' => false,
        _ => return Err(ErrorKind::InvalidData.into()),
    };
    let length = |at: usize| {
        let bytes = [greeting[at], greeting[at + 1]];
        u64::from(match is_big {
            true => u16::from_be_bytes(bytes),
            false => u16::from_le_bytes(bytes),
        })
        .next_multiple_of(4)
    };
    let own = length(6) + length(8);
    io::copy(&mut client.take(own), &mut io::sink())?;

    let fields = cookie.map_or([&[][..]; 2], |cookie| [COOKIE, cookie]);
    let mut message = greeting.to_vec();
    for (field, at) in fields.into_iter().zip([6, 8]) {
        let length = u16::try_from(field.len()).map_err(|_| ErrorKind::InvalidData)?;
        message[at..at + 2].copy_from_slice(&match is_big {
            true => length.to_be_bytes(),
            false => length.to_le_bytes(),
        });
        message.extend(field);
        message.resize(message.len().next_multiple_of(4), 0);
    }
    server.write_all(&message)
}

/// Passes on everything that one side says, with the files that X11 sends along, such as shared
/// memory. If one side is gone, the other one gets to know it.
fn pass(from: &UnixStream, to: &UnixStream) {
    let mut bytes = vec![0; 1 << 16];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FILES))];
    loop {
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let into = &mut [IoSliceMut::new(&mut bytes)];
        let count = match recvmsg(from, into, &mut control, RecvFlags::CMSG_CLOEXEC) {
            Err(Errno::INTR) => continue,
            Ok(message) if message.bytes > 0 => message.bytes,
            _ => break,
        };
        let files = control.drain().filter_map(|message| match message {
            RecvAncillaryMessage::ScmRights(files) => Some(files),
            _ => None,
        });
        let files: Vec<OwnedFd> = files.flatten().collect();
        if send(to, &bytes[..count], &files).is_err() {
            break;
        }
    }
    // What was sent already still arrives.
    let _ = from.shutdown(Shutdown::Both);
    let _ = to.shutdown(Shutdown::Both);
}

fn send(to: &UnixStream, mut bytes: &[u8], files: &[OwnedFd]) -> rustix::io::Result<()> {
    let mut files: Vec<BorrowedFd> = files.iter().map(AsFd::as_fd).collect();
    while !bytes.is_empty() {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FILES))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        if !files.is_empty() {
            control.push(SendAncillaryMessage::ScmRights(&files));
        }
        match sendmsg(
            to,
            &[IoSlice::new(bytes)],
            &mut control,
            SendFlags::NOSIGNAL,
        ) {
            Err(Errno::INTR) => {}
            sent => {
                bytes = &bytes[sent?..];
                files.clear();
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{fs::File, io::Seek};

    use super::*;

    fn entry(family: u16, fields: [&[u8]; 4]) -> Vec<u8> {
        let mut entry = family.to_be_bytes().to_vec();
        for field in fields {
            entry.extend(u16::try_from(field.len()).unwrap().to_be_bytes());
            entry.extend(field);
        }
        entry
    }

    #[test]
    fn only_a_cookie_for_this_server_is_taken() {
        let file = [
            entry(
                THIS_MACHINE,
                [b"other", b"0", COOKIE, b"of another machine"],
            ),
            entry(THIS_MACHINE, [b"here", b"1", COOKIE, b"of another server"]),
            entry(ANY_MACHINE, [b"", b"0", b"XDM-AUTHORIZATION-1", b"unknown"]),
            entry(0, [b"here", b"0", COOKIE, b"over the network"]),
            entry(THIS_MACHINE, [b"here", b"0", COOKIE, b"right"]),
            entry(ANY_MACHINE, [b"x", b"", COOKIE, b"any"]),
        ]
        .concat();
        assert_eq!(cookie(&file, "0", "here").unwrap(), b"right");
        assert_eq!(cookie(&file, "7", "here").unwrap(), b"any");
        assert_eq!(cookie(&file[..file.len() - 1], "7", "here"), None);
        assert_eq!(cookie(b"", "0", "here"), None);
    }

    #[test]
    fn a_screen_that_is_not_here_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let _server = UnixListener::bind(directory.path().join("X0")).unwrap();
        let find = |name| Display::find(name, directory.path(), None);
        for (name, reason) in [
            (None, "not set"),
            (Some(""), "not set"),
            (Some("localhost:10.0"), "no X11 screen"),
            (Some(":../../0"), "no X11 screen"),
            (Some(":0.x"), "no X11 screen"),
            (Some("wayland-0"), "no X11 screen"),
            (Some(":1"), "no X server"),
        ] {
            let refused = find(name).unwrap_err().to_string();
            assert!(refused.contains(reason), "{name:?}: {refused}");
        }
        assert_eq!(find(Some(":0.1")).unwrap().screen, ".1");
        assert_eq!(find(Some("unix:0")).unwrap().screen, "");
    }

    /// The server sees the user's cookie and the program's words, and the program never the cookie.
    #[test]
    fn a_program_gets_the_screen_and_not_the_permission() {
        let directory = tempfile::tempdir().unwrap();
        let sockets = directory.path().join("host");
        let inside = directory.path().join("root");
        fs::create_dir(&sockets).unwrap();
        fs::create_dir(&inside).unwrap();
        let server = UnixListener::bind(sockets.join("X0")).unwrap();
        let grants = directory.path().join("grants");
        fs::write(&grants, entry(ANY_MACHINE, [b"", b"0", COOKIE, b"secret"])).unwrap();
        let display = Display::find(Some(":0"), &sockets, Some(&grants)).unwrap();
        assert!(!format!("{display:?}").contains("cookie"));
        // The look whether somebody answers.
        drop(server.accept().unwrap());

        let window = Window::open(&display, File::open(&inside).unwrap().into()).unwrap();
        let socket = inside.join(format!("X{}", &window.name[1..]));
        for (order, lengths) in [(b'l', [18, 0, 6, 0]), (b'B', [0, 18, 0, 6])] {
            let mut program = UnixStream::connect(&socket).unwrap();
            // With a permission of its own, which means nothing here.
            let mut greeting = vec![order, 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            greeting[if order == b'l' { 6 } else { 7 }] = 3;
            greeting[if order == b'l' { 8 } else { 9 }] = 5;
            greeting.extend(b"own\0wrong\0\0\0");
            greeting.extend(b"draw");
            program.write_all(&greeting).unwrap();
            let (mut seen, _) = server.accept().unwrap();
            let mut message = [0; 12 + 20 + 8 + 4];
            seen.read_exact(&mut message).unwrap();
            assert_eq!(message[..6], greeting[..6]);
            assert_eq!(message[6..10], lengths);
            assert_eq!(message[12..], *b"MIT-MAGIC-COOKIE-1\0\0secret\0\0draw");

            // A file goes the same way, and more than one message fits.
            let mut shared = tempfile::tempfile().unwrap();
            let answer = vec![7; 300_000];
            thread::scope(|scope| {
                scope.spawn(|| send(&seen, &answer, &[shared.try_clone().unwrap().into()]));
                let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
                let mut control = RecvAncillaryBuffer::new(&mut space);
                let mut start = [0; 1000];
                let into = &mut [IoSliceMut::new(&mut start)];
                let got = recvmsg(&program, into, &mut control, RecvFlags::empty()).unwrap();
                let Some(RecvAncillaryMessage::ScmRights(mut files)) = control.drain().next()
                else {
                    panic!("no file came")
                };
                File::from(files.next().unwrap())
                    .write_all(b"seen")
                    .unwrap();
                let mut rest = vec![0; answer.len() - got.bytes];
                program.read_exact(&mut rest).unwrap();
                assert!(rest.iter().all(|&byte| byte == 7));
            });
            shared.rewind().unwrap();
            assert_eq!(io::read_to_string(shared).unwrap(), "seen");

            // The end of the server is the end for the program.
            drop(seen);
            assert_eq!(program.read(&mut [0; 1]).unwrap(), 0);
        }
        let mode = fs::metadata(&socket).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        drop(window);
        assert!(UnixStream::connect(&socket).is_err());
        assert_eq!(fs::read_dir(&inside).unwrap().count(), 0);
    }
}
