//! Devices and a server on this computer, each with a real folder.

use super::client::{Client, News, Question, Reply};
use super::key::Key;
use super::link::Link;
use super::run::{State, Syncing};
use super::server::Server;
use super::shelf::tests::Place;
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Host {
    place: Place,
    key: Key,
    server: Server,
}

struct Device {
    place: Place,
    client: Client,
}

impl Host {
    fn new(name: &str) -> Self {
        let place = Place::new(&format!("{name}-server"));
        let key = Key::random().unwrap();
        let server = Self::start(&place, &key, 0);
        Self { place, key, server }
    }

    fn start(place: &Place, key: &Key, port: u16) -> Server {
        let state = place.state();
        // The port may still be in use for a moment after a server stopped.
        for _ in 0..100 {
            if let Ok(server) = Server::start(place, &state, true, key.clone(), port, |_| {}) {
                server.count();
                return server;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the server does not start");
    }

    /// Ends as if the power went out, and starts again.
    fn again(self) -> Self {
        let Self { place, key, server } = self;
        let port = server.port;
        drop(server);
        let _ = fs::remove_file(place.state().join("server/seen.json"));
        Self { server: Self::start(&place, &key, port), place, key }
    }

    fn link(&self) -> Link {
        Link::new(&format!("127.0.0.1:{}", self.server.port), &self.key.to_string()).unwrap()
    }

    fn device(&self, name: &str) -> Device {
        self.known_device(Place::new(name))
    }

    fn known_device(&self, place: Place) -> Device {
        let stop = Arc::default();
        let client = Client::open(&place, &place.state(), self.link(), true, stop).unwrap();
        Device { place, client }
    }
}

impl Device {
    /// Compares until nothing is left to do.
    fn try_sync(&mut self, mut reply: Option<Reply>) -> std::io::Result<(News, Option<Question>)> {
        let mut news = News::default();
        for _ in 0..30 {
            let turn = self.client.round(reply.take(), &|_, _| {});
            news.add(self.client.news());
            let turn = turn?;
            if turn.soon {
                std::thread::sleep(Duration::from_millis(70));
            } else if !turn.on {
                return Ok((news, turn.ask));
            }
        }
        panic!("this never ends: {news:?}");
    }

    /// As if Flint was started again, without having had the time to write anything down.
    fn again(&self, link: &Link) -> Client {
        let stop = Arc::default();
        Client::open(&self.place, &self.place.state(), link.clone(), true, stop).unwrap()
    }

    fn sync(&mut self) -> News {
        let (news, ask) = self.try_sync(None).unwrap();
        assert_eq!((ask, news.problems.len()), (None, 0), "{news:?}");
        news
    }

    fn visible(&self) -> Vec<(String, String)> {
        self.place.all().into_iter().filter(|f| !f.0.starts_with('.')).collect()
    }
}

/// Everything that is not hidden.
fn visible(place: &Place) -> Vec<(String, String)> {
    place.all().into_iter().filter(|f| !f.0.starts_with('.')).collect()
}

fn files(all: &[(&str, &str)]) -> Vec<(String, String)> {
    all.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
}

#[test]
fn devices_get_what_others_wrote() {
    let host = Host::new("across");
    host.place.write("Old.md", "from the server");
    let host = Host { server: Host::start(&host.place, &host.key, 0), ..host };
    let (mut a, mut b) = (host.device("across-a"), host.device("across-b"));
    a.place.write("Sub/New.md", "from a");
    a.place.write(".obsidian/app.json", "{}");
    // Larger than what is sent in one go, and more files than that as well.
    let large = "0123456789abcdef".repeat(600_000);
    a.place.write("Sub/large.bin", &large);
    for i in 0..230 {
        a.place.write(&format!("Many/{i}.md"), &format!("note {i}"));
    }
    // Both have files, so somebody has to agree.
    let (news, ask) = a.try_sync(None).unwrap();
    let first = Question::First { here: 232, there: 1, same: 0, different: 0 };
    assert_eq!((news, ask), (News::default(), Some(first)));
    assert_eq!(visible(&host.place).len(), 1);
    let (news, ask) = a.try_sync(Some(Reply::Go)).unwrap();
    assert_eq!((news.received, news.sent, ask), (1, 232, None));
    assert_eq!((b.sync().received, b.sync()), (233, News::default()));
    let all = visible(&host.place);
    assert_eq!((all.len(), &all, &all), (233, &a.visible(), &b.visible()));
    assert_eq!(b.place.read("Sub/large.bin").len(), large.len());
    assert!(!b.place.join(".obsidian").exists() && !host.place.join(".obsidian").exists());
    // Times are the same everywhere, because notes are sorted by them.
    let time = |p: &Place| fs::metadata(p.join("Sub/New.md")).unwrap().modified().unwrap();
    let apart = time(&a.place).duration_since(time(&b.place)).unwrap();
    assert!(apart < Duration::from_millis(1), "{apart:?}");
}

#[test]
fn changes_go_in_both_directions() {
    let host = Host::new("both");
    let (mut a, mut b) = (host.device("both-a"), host.device("both-b"));
    a.place.write("A.md", "one\n");
    a.place.write("Dir/B.md", "two\n");
    a.place.write("Dir/pic.png", "picture");
    a.sync();
    b.sync();
    b.place.write("A.md", "one more\n");
    assert_eq!(b.sync().sent, 1);
    assert_eq!(a.sync().received, 1);
    assert_eq!(a.place.read("A.md"), "one more\n");
    // The version before is kept on every device and on the server.
    for place in [&a.place, &host.place] {
        let old = crate::history::versions(&place.state(), "A.md".as_ref());
        assert_eq!(fs::read_to_string(&old[0].file).unwrap(), "one\n");
    }
    // A folder with another name is not sent again, and nothing goes to the trash.
    fs::rename(a.place.join("Dir"), a.place.join("Folder")).unwrap();
    let news = a.sync();
    assert_eq!((news.sent, news.removed), (0, 2));
    let news = b.sync();
    let moved = [("Dir/B.md", "Folder/B.md"), ("Dir/pic.png", "Folder/pic.png")];
    assert_eq!(news.moved, moved.map(|(a, b)| (a.into(), b.into())));
    let now = [("A.md", "one more\n"), ("Folder/B.md", "two\n"), ("Folder/pic.png", "picture")];
    assert_eq!((b.place.all(), host.place.all()), (files(&now), files(&now)));
    // The same for a picture that only got another name a moment ago.
    std::thread::sleep(Duration::from_millis(120));
    a.sync();
    fs::rename(a.place.join("Folder/pic.png"), a.place.join("Folder/new.png")).unwrap();
    let news = a.sync();
    assert_eq!((news.sent, news.removed), (0, 1));
    assert_eq!(b.sync().moved, [("Folder/pic.png".into(), "Folder/new.png".into())]);
    assert!(!host.place.join(".trash").exists());
    fs::rename(a.place.join("Folder/new.png"), a.place.join("Folder/pic.png")).unwrap();
    a.sync();
    b.sync();
    // Deleted files are in the trash everywhere else.
    fs::remove_file(b.place.join("Folder/B.md")).unwrap();
    assert_eq!(b.sync().removed, 1);
    let news = a.sync();
    assert_eq!(news.trashed, [(".trash/B.md".into(), "Folder/B.md".into())]);
    assert_eq!(host.place.read(".trash/B.md"), "two\n");
    assert_eq!((a.visible(), a.visible().len()), (b.visible(), 2));
}

#[test]
fn changes_to_the_same_note_are_joined() {
    let host = Host::new("join");
    let (mut a, mut b) = (host.device("join-a"), host.device("join-b"));
    a.place.write("List.md", "# List\n\n- [ ] Beans\n- [ ] Soil\n");
    a.sync();
    b.sync();
    a.place.write("List.md", "# List\n\n- [x] Beans\n- [ ] Soil\n- [ ] Peas\n");
    b.place.write("List.md", "# List\n\n- [ ] Beans\n- [x] Soil\n- [ ] Corn\n");
    a.sync();
    let news = b.sync();
    assert_eq!((news.joined, news.sent, news.doubled.len()), (1, 1, 0));
    a.sync();
    let joined = "# List\n\n- [x] Beans\n- [x] Soil\n- [ ] Peas\n- [ ] Corn\n";
    for place in [&a.place, &b.place, &host.place] {
        assert_eq!(visible(place), files(&[("List.md", joined)]));
    }
}

#[test]
fn both_versions_stay_if_they_do_not_fit() {
    let host = Host::new("double");
    let (mut a, mut b) = (host.device("double-a"), host.device("double-b"));
    a.place.write("A.md", "Water the beans\n");
    a.place.write("pic.png", "0");
    a.sync();
    b.sync();
    a.place.write("A.md", "Water the peas\n");
    a.place.write("pic.png", "1");
    a.sync();
    std::thread::sleep(Duration::from_millis(5));
    b.place.write("A.md", "Water the corn\n");
    b.place.write("pic.png", "2");
    let news = b.sync();
    let two = [("A.md", "A (other version).md"), ("pic.png", "pic (other version).png")];
    assert_eq!(news.doubled, two.map(|(a, b)| (a.into(), b.into())));
    a.sync();
    // The newer one keeps the name.
    let all = [
        ("A (other version).md", "Water the peas\n"),
        ("A.md", "Water the corn\n"),
        ("pic (other version).png", "1"),
        ("pic.png", "2"),
    ];
    for place in [&a.place, &b.place, &host.place] {
        assert_eq!(visible(place), files(&all));
    }
    // The same with the older one on the device that comes last.
    b.place.write("A.md", "Water the roses\n");
    std::thread::sleep(Duration::from_millis(5));
    a.place.write("A.md", "Water the lawn\n");
    a.sync();
    b.sync();
    a.sync();
    for place in [&a.place, &b.place, &host.place] {
        assert_eq!(place.read("A.md"), "Water the lawn\n");
        assert_eq!(place.read("A (other version) 1.md"), "Water the roses\n");
    }
}

#[test]
fn a_change_counts_more_than_deleting() {
    let host = Host::new("edit");
    let (mut a, mut b) = (host.device("edit-a"), host.device("edit-b"));
    a.place.write("A.md", "a\n");
    a.place.write("B.md", "b\n");
    a.sync();
    b.sync();
    fs::remove_file(a.place.join("A.md")).unwrap();
    b.place.write("A.md", "a\nmore\n");
    a.place.write("B.md", "b\nmore\n");
    fs::remove_file(b.place.join("B.md")).unwrap();
    a.sync();
    b.sync();
    a.sync();
    for place in [&a.place, &b.place, &host.place] {
        assert_eq!(visible(place), files(&[("A.md", "a\nmore\n"), ("B.md", "b\nmore\n")]));
    }
    // A note that got another name on one device and new lines on the other.
    fs::rename(a.place.join("A.md"), a.place.join("New.md")).unwrap();
    b.place.write("A.md", "a\nmore\nand more\n");
    a.sync();
    b.sync();
    fs::rename(b.place.join("B.md"), b.place.join("Newer.md")).unwrap();
    a.place.write("B.md", "b\nmore\nand more\n");
    a.sync();
    b.sync();
    a.sync();
    let all = [("New.md", "a\nmore\nand more\n"), ("Newer.md", "b\nmore\nand more\n")];
    for place in [&a.place, &b.place, &host.place] {
        assert_eq!(visible(place), files(&all));
    }
}

#[test]
fn many_files_do_not_vanish_without_a_question() {
    let host = Host::new("many");
    let (mut a, mut b) = (host.device("many-a"), host.device("many-b"));
    for i in 0..20 {
        a.place.write(&format!("Dir/{i}.md"), &format!("note {i}"));
    }
    a.place.write("Stays.md", "x");
    a.sync();
    b.sync();
    // As if a drive was missing. What is new goes on in the meantime.
    fs::rename(b.place.join("Dir"), b.place.state().join("Dir")).unwrap();
    b.place.write("New.md", "new");
    let gone = Question::Gone { here: 0, there: 20, of: 22 };
    let (news, ask) = b.try_sync(None).unwrap();
    assert_eq!((news.sent, news.removed, ask), (1, 0, Some(gone)));
    assert_eq!(visible(&host.place).len(), 22);
    // Asking again changes nothing.
    assert_eq!(b.try_sync(None).unwrap(), (News::default(), Some(gone)));
    let (news, ask) = b.try_sync(Some(Reply::Back)).unwrap();
    assert_eq!((news.received, ask), (20, None));
    // This time it is meant.
    fs::remove_dir_all(b.place.join("Dir")).unwrap();
    assert_eq!(b.try_sync(None).unwrap().1, Some(gone));
    assert_eq!(b.try_sync(Some(Reply::Go)).unwrap().0.removed, 20);
    // The new note came in the meantime.
    let gone = Question::Gone { here: 20, there: 0, of: 22 };
    assert_eq!(a.try_sync(None).unwrap().1, Some(gone));
    a.try_sync(Some(Reply::Go)).unwrap();
    assert_eq!(a.visible(), files(&[("New.md", "new"), ("Stays.md", "x")]));
    // A few are no reason to ask.
    fs::remove_file(a.place.join("New.md")).unwrap();
    assert_eq!(a.sync().removed, 1);
}

#[test]
fn the_server_can_go_away_and_come_back() {
    let host = Host::new("again");
    let mut a = host.device("again-a");
    a.place.write("A.md", "one");
    a.sync();
    let port = host.server.port;
    let Host { place, key, server } = host;
    drop(server);
    a.place.write("A.md", "two");
    let e = a.try_sync(None).unwrap_err().to_string();
    assert_eq!(e, format!("No server answers at 127.0.0.1, port {port}"));
    // Somebody writes into the folder while there is no server.
    place.write("B.md", "b");
    let host = Host { server: Host::start(&place, &key, port), place, key };
    let news = a.sync();
    assert_eq!((news.sent, news.received), (1, 1));
    // Starting again between two comparisons goes unnoticed.
    let Host { place, key, server } = host;
    drop(server);
    let host = Host { server: Host::start(&place, &key, port), place, key };
    a.place.write("A.md", "three");
    assert_eq!(a.sync().sent, 1);
    assert_eq!(host.place.read("A.md"), "three");
    // A device that starts again knows what it knew.
    let Device { place, client } = a;
    client.remember();
    drop(client);
    let mut a = host.known_device(place);
    assert_eq!(a.sync(), News::default());
    // Without the folder nothing is deleted anywhere, as long as the server did not look. Windows
    // tells it at once, and two files that are gone are not enough for the server to have doubts.
    if cfg!(windows) {
        return;
    }
    fs::rename(&*host.place, host.place.state().join("away")).unwrap();
    fs::create_dir(&*host.place).unwrap();
    a.place.write("C.md", "c");
    a.sync();
    assert_eq!(a.visible().len(), 3);
}

#[test]
fn what_the_server_cannot_read_is_not_gone() {
    let mut host = Host::new("unclear");
    let mut a = host.device("unclear-a");
    let paths = ["A.md", "Dir/B.md", "Dir/pic.png", "Else/C.md", "pic.png"];
    paths.iter().for_each(|p| a.place.write(p, "x"));
    a.sync();
    // It starts again, right after the picture was written.
    host.place.write("pic.png", "x");
    host = host.again();
    assert_eq!((a.sync(), a.visible().len()), (News::default(), 5));
    drop(host.link());
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let mode = |place: &Place, path: &str, mode| {
            fs::set_permissions(place.join(path), PermissionsExt::from_mode(mode)).unwrap();
        };
        mode(&host.place, "A.md", 0);
        // A folder is somewhere else now, and there is a link in its place.
        let away = host.place.state().join("away");
        fs::rename(host.place.join("Dir"), &away).unwrap();
        symlink(&away, host.place.join("Dir")).unwrap();
        // The same on the device.
        let away = a.place.state().join("away");
        fs::rename(a.place.join("Else"), &away).unwrap();
        symlink(&away, a.place.join("Else")).unwrap();
        host = host.again();
        let (news, ask) = a.try_sync(None).unwrap();
        assert_eq!((news.removed, news.trashed.len(), ask), (0, 0, None));
        assert_eq!(news.problems["Dir"], "On the server: It is a link to something else");
        assert_eq!(news.problems["Else"], "It is a link to something else");
        assert!(host.place.join("Else/C.md").exists() && a.place.join("Dir/B.md").exists());
        assert!(a.place.join("A.md").exists());
        // Everything else goes on.
        a.place.write("New.md", "new");
        assert_eq!(a.try_sync(None).unwrap().0.sent, 1);
        // The same with a folder that nobody may look into, and it is fine again afterwards.
        mode(&host.place, "A.md", 0o644);
        fs::remove_file(host.place.join("Dir")).unwrap();
        fs::rename(host.place.state().join("away"), host.place.join("Dir")).unwrap();
        mode(&host.place, "Dir", 0);
        host = host.again();
        // Nothing is closed to the administrator.
        if fs::read_dir(host.place.join("Dir")).is_err() {
            let (news, _) = a.try_sync(None).unwrap();
            assert_eq!(news.problems["Dir"], "On the server: It cannot be read");
            assert_eq!((news.trashed.len(), a.visible().len()), (0, 5));
        }
        mode(&host.place, "Dir", 0o755);
        fs::remove_file(a.place.join("Else")).unwrap();
        fs::rename(a.place.state().join("away"), a.place.join("Else")).unwrap();
        host = host.again();
        assert_eq!(a.sync(), News::default());
        assert_eq!(a.visible(), visible(&host.place));
    }
}

#[test]
fn an_empty_folder_of_the_server_is_not_believed() {
    let host = Host::new("empty");
    let mut a = host.device("empty-a");
    for i in 0..4 {
        a.place.write(&format!("{i}.md"), "x");
    }
    a.sync();
    let away = host.place.state().join("away");
    fs::create_dir_all(&away).unwrap();
    for i in 0..4 {
        fs::rename(host.place.join(format!("{i}.md")), away.join(format!("{i}.md"))).unwrap();
    }
    let start = Instant::now();
    let why = loop {
        match a.try_sync(None) {
            Err(e) => break e.to_string(),
            Ok(_) => std::thread::sleep(Duration::from_millis(20)),
        }
        assert!(start.elapsed() < Duration::from_secs(10));
    };
    assert_eq!(why, "All files are gone from the folder of the server. Is a drive missing?");
    assert_eq!(a.visible().len(), 4);
    for i in 0..4 {
        fs::rename(away.join(format!("{i}.md")), host.place.join(format!("{i}.md"))).unwrap();
    }
    while a.try_sync(None).is_err() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(a.visible().len(), 4);
}

#[test]
fn what_one_server_has_is_not_gone_from_another() {
    let (one, two) = (Host::new("one"), Host::new("two"));
    let mut a = one.device("servers");
    for i in 0..20 {
        a.place.write(&format!("{i}.md"), &i.to_string());
    }
    assert_eq!(a.sync().sent, 20);
    // The other one happens to have nearly the same, and nobody deleted what is missing there.
    for i in 0..18 {
        two.place.write(&format!("{i}.md"), &i.to_string());
    }
    two.place.write("Other.md", "other");
    let two = two.again();
    a.client = a.again(&two.link());
    let (news, ask) = a.try_sync(None).unwrap();
    let first = Question::First { here: 2, there: 1, same: 18, different: 0 };
    assert_eq!((news, ask), (News::default(), Some(first)));
    let (news, ask) = a.try_sync(Some(Reply::Go)).unwrap();
    assert_eq!((news.received, news.sent, news.trashed.len(), ask), (1, 2, 0, None));
    assert_eq!((a.visible().len(), visible(&two.place)), (21, a.visible()));
    // A server can get another address, and is still the same one.
    fs::remove_file(a.place.join("3.md")).unwrap();
    let link = Link { address: format!("localhost:{}", two.server.port), ..two.link() };
    a.client = a.again(&link);
    assert_eq!(a.sync().removed, 1);
    assert_eq!(visible(&two.place).len(), 20);
}

#[test]
fn other_programs_can_write_into_the_folder_of_the_server() {
    let host = Host::new("direct");
    let mut a = host.device("direct-a");
    a.place.write("A.md", "a\n");
    a.sync();
    host.place.write("A.md", "a\nserver\n");
    host.place.write("Sub/B.md", "b\n");
    let start = Instant::now();
    while a.visible().len() < 2 {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
        a.sync();
    }
    assert_eq!(a.visible(), files(&[("A.md", "a\nserver\n"), ("Sub/B.md", "b\n")]));
    // The server has not noticed this yet, but it never replaces what it does not know.
    host.place.write("A.md", "a\nserver again\n");
    a.place.write("A.md", "device\na\nserver\n");
    let start = Instant::now();
    while host.place.read("A.md") != "device\na\nserver again\n" {
        assert!(start.elapsed() < Duration::from_secs(10), "{}", host.place.read("A.md"));
        a.sync();
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn folders_that_are_nearly_the_same_can_meet() {
    let host = Host::new("meet");
    for (path, text) in [("Same.md", "same"), ("Longer.md", "a\nb\n"), ("Other.md", "server")] {
        host.place.write(path, text);
    }
    let host = Host { server: Host::start(&host.place, &host.key, 0), ..host };
    let mut a = host.device("meet-a");
    a.place.write("Same.md", "same");
    // Nothing here is new to the server, so there is nothing to ask.
    assert_eq!(a.sync().received, 2);
    let mut b = host.device("meet-b");
    std::thread::sleep(Duration::from_millis(5));
    for (path, text) in [("Same.md", "same"), ("Longer.md", "a\nb\nc\n"), ("Other.md", "device")] {
        b.place.write(path, text);
    }
    let first = Question::First { here: 0, there: 0, same: 1, different: 2 };
    assert_eq!(b.try_sync(None).unwrap().1, Some(first));
    assert_eq!(b.visible().len(), 3);
    let (news, _) = b.try_sync(Some(Reply::Go)).unwrap();
    // One has all that is in the other, and of the last one both versions stay.
    assert_eq!((news.joined, news.doubled.len()), (1, 1));
    let all = [
        ("Longer.md", "a\nb\nc\n"),
        ("Other (other version).md", "server"),
        ("Other.md", "device"),
        ("Same.md", "same"),
    ];
    assert_eq!((visible(&host.place), b.visible()), (files(&all), files(&all)));
}

/// Numbers that look random and are the same in every run.
fn dice(seed: u64) -> impl FnMut(usize) -> usize {
    let mut x = (seed + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    move |n| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 11) as usize % n.max(1)
    }
}

/// Passes on what a device and a server say to each other, until the line breaks somewhere.
fn unreliable(server: u16, seed: u64) -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut roll = dice(seed);
        for stream in listener.incoming() {
            let (Ok(a), Ok(b)) = (stream, TcpStream::connect(("127.0.0.1", server))) else {
                return;
            };
            let most = 300 + roll(12_000) as u64;
            for (from, mut to) in [
                (a.try_clone().unwrap(), b.try_clone().unwrap()),
                (b.try_clone().unwrap(), a.try_clone().unwrap()),
            ] {
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut (&from).take(most), &mut to);
                    let _ = (from.shutdown(Shutdown::Both), to.shutdown(Shutdown::Both));
                });
            }
        }
    });
    port
}

/// Three people who write, rename and delete whatever they like and sync now and then. Their lines
/// can break anywhere, and Flint may end without having written down what it knows.
fn chaos(seed: u64, breaks: bool) {
    let mut roll = dice(seed);
    let kind = if breaks { "breaks" } else { "chaos" };
    let mut host = Host::new(&format!("{kind}-{seed}"));
    let place = |i: usize| Place::new(&format!("{kind}-{seed}-{i}"));
    let mut devices: Vec<Device> = (0..3).map(|i| host.known_device(place(i))).collect();
    if breaks {
        let port = unreliable(host.server.port, seed);
        let link = Link { address: format!("127.0.0.1:{port}"), key: host.key.clone() };
        devices.iter_mut().for_each(|d| d.client = d.again(&link));
    }
    // Every line has a word that is nowhere else. Those that nobody removed must survive.
    let (mut written, mut removed) = (0, BTreeSet::new());
    let words = |text: &str| -> Vec<String> {
        text.split_whitespace().filter(|w| w.starts_with("word")).map(str::to_owned).collect()
    };
    let paths = ["A.md", "B.md", "Dir/A.md", "Dir/C.md", "Dir/Sub/D.md", "E.txt"];
    for _ in 0..60 {
        if roll(20) == 0 {
            host = host.again();
        }
        let device = &mut devices[roll(3)];
        let there = device.visible();
        let some = there.get(roll(there.len())).cloned();
        match (roll(10), some) {
            (0..=2, _) => match device.try_sync(Some(Reply::Go)) {
                Err(e) if !breaks => panic!("seed {seed}: {e}"),
                Err(_) if roll(3) == 0 => {
                    let link = device.client.link.clone();
                    device.client = device.again(&link);
                }
                _ => {}
            },
            (3, _) => {
                let path = paths[roll(paths.len())];
                if !device.place.join(path).exists() {
                    written += 1;
                    let more = if breaks { "x".repeat(roll(3000)) } else { String::new() };
                    device.place.write(path, &format!("word{written} begins {path} {more}\n"));
                }
            }
            (4..=7, Some((path, text))) => {
                let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
                written += 1;
                let new = format!("word{written} is a line");
                let at = roll(lines.len() + 1);
                match roll(3) {
                    0 if at < lines.len() => {
                        removed.extend(words(&lines[at]));
                        lines[at] = new;
                    }
                    1 => lines.push(new),
                    _ => lines.insert(at, new),
                }
                device.place.write(&path, &(lines.join("\n") + "\n"));
            }
            (8, Some((path, _))) => {
                let to = paths[roll(paths.len())];
                let (from, to) = (device.place.join(&path), device.place.join(to));
                if !to.exists() && !to.starts_with(&from) {
                    fs::create_dir_all(to.parent().unwrap()).unwrap();
                    fs::rename(from, to).unwrap();
                }
            }
            (9, Some((path, text))) => {
                removed.extend(words(&text));
                fs::remove_file(device.place.join(path)).unwrap();
            }
            _ => {}
        }
    }
    let link = host.link();
    devices.iter_mut().for_each(|d| d.client = d.again(&link));
    settled(&mut devices, &host, seed);
    let end = visible(&host.place);
    let all: String = end.iter().map(|f| f.1.as_str()).collect::<Vec<_>>().join("\n");
    let left: BTreeSet<String> = words(&all).into_iter().collect();
    for i in 1..=written {
        let word = format!("word{i}");
        assert!(left.contains(&word) || removed.contains(&word), "seed {seed}: {word} is lost");
    }
}

/// Everybody syncs until nothing is new to anybody. Then all folders have to be the same.
fn settled(devices: &mut [Device], host: &Host, seed: u64) {
    for turn in 0.. {
        assert!(turn < 12, "seed {seed}: the devices never agree");
        let mut still = false;
        for device in &mut *devices {
            let (news, ask) = device.try_sync(Some(Reply::Go)).unwrap();
            assert!(news.problems.is_empty(), "seed {seed}: {news:?}");
            still |= news != News::default() || ask.is_some();
        }
        if !still {
            break;
        }
    }
    let end = visible(&host.place);
    for device in devices {
        assert_eq!(device.visible(), end, "seed {seed}");
        // Nothing is left behind.
        let odd = |f: &&(String, String)| f.0.contains(".part") || f.0.contains("flint-tmp");
        assert_eq!(device.place.all().iter().find(odd), None);
    }
}

/// How often something is tried. More can be asked for to look for rare mistakes.
fn often(usual: u64) -> std::ops::Range<u64> {
    let read = |name| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let from = read("FLINT_SEED").unwrap_or(0);
    from..from + read("FLINT_TRIES").unwrap_or(usual)
}

/// Does something several times at once, because most of the time goes into waiting.
fn many(usual: u64, f: impl Fn(u64) + Sync) {
    std::thread::scope(|s| {
        for part in 0..4 {
            let f = &f;
            s.spawn(move || often(usual).filter(|seed| seed % 4 == part).for_each(f));
        }
    });
}

#[test]
fn nothing_gets_lost_whatever_people_do() {
    many(40, |seed| chaos(seed, false));
}

#[test]
fn nothing_gets_lost_when_lines_break() {
    many(40, |seed| chaos(seed, true));
}

/// Three devices whose notes are changed all the time, also while they are being synced.
fn all_at_once(seed: u64) {
    let host = Host::new(&format!("once-{seed}"));
    let place = |i: usize| Place::new(&format!("once-{seed}-{i}"));
    let mut devices: Vec<Device> = (0..3).map(|i| host.known_device(place(i))).collect();
    let paths = ["A.md", "B.md", "Dir/C.md"];
    paths.iter().for_each(|p| devices[0].place.write(p, "begin\nend\n"));
    settled(&mut devices, &host, seed);
    let writing = AtomicUsize::new(3);
    std::thread::scope(|s| {
        for (i, device) in devices.iter_mut().enumerate() {
            let writing = &writing;
            let root = device.place.to_owned();
            s.spawn(move || {
                let mut roll = dice(seed * 3 + i as u64);
                for n in 0..40 {
                    std::thread::sleep(Duration::from_millis(roll(12) as u64));
                    let path = root.join(paths[roll(3)]);
                    // This is what Flint does when it saves.
                    let _alone = crate::vault::alone();
                    let Ok(text) = fs::read_to_string(&path) else { continue };
                    let mut lines: Vec<&str> = text.lines().collect();
                    let new = format!("word-{i}-{n} is a line");
                    lines.insert(roll(lines.len() + 1), &new);
                    crate::vault::write_atomic(&path, &(lines.join("\n") + "\n")).unwrap();
                }
                writing.fetch_sub(1, Ordering::Relaxed);
            });
            s.spawn(move || {
                while writing.load(Ordering::Relaxed) > 0 {
                    device.client.round(None, &|_, _| {}).unwrap();
                }
            });
        }
    });
    settled(&mut devices, &host, seed);
    let end = visible(&host.place);
    // Everything fits together, so there is no reason for a second version of anything.
    assert_eq!(end.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), paths, "seed {seed}");
    let all: String = end.into_iter().map(|f| f.1).collect();
    for word in (0..3).flat_map(|i| (0..40).map(move |n| format!("word-{i}-{n} "))) {
        assert_eq!(all.matches(&word).count(), 1, "seed {seed}: {word} in {all}");
    }
}

#[test]
fn everybody_can_write_at_the_same_time() {
    many(4, all_at_once);
}

/// Waits until something is true.
fn until(what: &str, f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(15), "this does not happen: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn background(place: &Place, host: &Host) -> Syncing {
    Syncing::start(place, &place.state(), host.link(), true, || {})
}

#[test]
fn folders_stay_the_same_in_the_background() {
    let host = Host::new("run");
    let (a, b) = (Place::new("run-a"), Place::new("run-b"));
    a.write("A.md", "a\n");
    let (sync_a, sync_b) = (background(&a, &host), background(&b, &host));
    until("the first note arrives", || b.join("A.md").exists());
    // Without looking at the clock: both wait for changes, here and on the server.
    b.write("A.md", "a\nb\n");
    until("a change arrives", || a.read("A.md") == "a\nb\n");
    fs::create_dir(a.join("Dir")).unwrap();
    a.write("Dir/B.md", "b");
    until("a note in a new folder arrives", || b.join("Dir/B.md").exists());
    a.write("Dir/C.md", "c");
    until("another note there arrives", || b.join("Dir/C.md").exists());
    fs::rename(a.join("Dir/B.md"), a.join("Moved.md")).unwrap();
    until("the new name arrives", || b.join("Moved.md").exists() && !b.join("Dir/B.md").exists());
    // The files are there a moment before this is told.
    let news = std::cell::RefCell::new(News::default());
    until("it is told", || {
        sync_b.news().into_iter().for_each(|n| news.borrow_mut().add(n));
        !news.borrow().moved.is_empty()
    });
    let news = news.into_inner();
    assert_eq!(news.moved, [("Dir/B.md".into(), "Moved.md".into())]);
    assert!(news.received >= 3 && sync_a.status().problems.is_empty());
    // The server goes away for a while.
    let port = host.server.port;
    let Host { place, key, server } = host;
    drop(server);
    let offline = |s: &Syncing| matches!(s.status().state, State::Trouble(_));
    until("both notice", || offline(&sync_a) && offline(&sync_b));
    a.write("A.md", "a\nb\nlater\n");
    let host = Host { server: Host::start(&place, &key, port), place, key };
    until("they go on", || b.read("A.md") == "a\nb\nlater\n");
    // Whoever closes Flint does not have to wait for anything.
    a.write("Last.md", "x");
    sync_a.close(Duration::from_secs(5));
    assert_eq!(host.place.read("Last.md"), "x");
    drop(sync_b);
    assert!(host.server.devices().len() <= 1);
}

#[test]
fn one_flint_at_a_time_takes_care_of_a_folder() {
    let host = Host::new("claim");
    host.place.write("There.md", "x");
    let host = Host { server: Host::start(&host.place, &host.key, 0), ..host };
    let a = Place::new("claim-a");
    a.write("Here.md", "y");
    let first = background(&a, &host);
    until("it asks", || first.status().ask.is_some());
    let second = background(&a, &host);
    until("the other one waits", || second.status().state == State::Elsewhere);
    assert_eq!(a.all().len(), 1);
    first.answer(Reply::Go);
    until("both folders are the same", || a.all().len() == 2 && host.place.all().len() == 2);
    drop(first);
    a.write("New.md", "z");
    until("the other one goes on", || host.place.join("New.md").exists());
    let start = Instant::now();
    drop(second);
    assert!(start.elapsed() < Duration::from_secs(1));
    // A key that is wrong is no reason to do anything.
    let link = Link::new(&host.link().address, &Key::random().unwrap().to_string()).unwrap();
    let wrong = Syncing::start(&a, &a.state(), link, true, || {});
    let why = State::Trouble("The server does not accept this key".into());
    until("the key is refused", || wrong.status().state == why);
}
