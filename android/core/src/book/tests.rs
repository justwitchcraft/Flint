use super::*;
use crate::sync::{Server, own_key};
use std::time::Instant;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("flint-phone-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        Self(dir.canonicalize().unwrap())
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join("notes").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.0.join("notes").join(path)).unwrap_or_default()
    }

    fn open(&self) -> Value {
        let (root, state) = (self.0.join("notes"), self.0.join("state"));
        ask(json!({ "do": "open", "root": root, "state": state, "device": "Phone" }))
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ask(what: Value) -> Value {
    serde_json::from_str(&call(&what.to_string())).unwrap()
}

/// Only one folder can be open, so the tests take turns.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    lock(&TURN)
}

#[test]
fn notes_are_listed_written_and_joined() {
    let _turn = turn();
    let d = Dir::new("notes");
    d.write("Garden.md", "# Garden\n\nPlant **beans** in [[Beds|the beds]].\n");
    d.write("Home/Beds.md", "one\n\ntwo\n");
    assert_eq!(d.open()["state"], "off");

    let all = ask(json!({ "do": "folder", "path": "" }));
    assert_eq!(all["folders"][0]["name"], "Home");
    assert_eq!(all["folders"][0]["count"], 1);
    assert_eq!(all["notes"][0]["text"], "Plant beans in the beds.");

    // Another program changes the note while it is open here.
    let base = "one\n\ntwo\n";
    d.write("Home/Beds.md", "one\n\ntwo and a half\n");
    let save = |base: &str, text: &str| {
        ask(json!({ "do": "save", "path": "Home/Beds.md", "base": base, "text": text }))
    };
    let joined = save(base, "zero\n\ntwo\n");
    assert_eq!(joined["text"], "zero\n\ntwo and a half\n");
    assert_eq!(d.read("Home/Beds.md"), "zero\n\ntwo and a half\n");
    d.write("Home/Beds.md", "three\n");
    let both = save("zero\n", "four\n");
    assert!(both["say"].as_str().unwrap().contains("Beds (other version)"));
    assert_eq!(
        (d.read("Home/Beds.md"), d.read("Home/Beds (other version).md")),
        ("four\n".into(), "three\n".into())
    );
    let old = ask(json!({ "do": "versions", "path": "Home/Beds.md" }));
    assert!(!old["versions"].as_array().unwrap().is_empty());

    // Links follow a note that gets another name, and that can be taken back.
    let moved = ask(json!({ "do": "rename", "path": "Home/Beds.md", "name": "Beds: raised" }));
    assert!(moved["error"].is_null(), "{moved}");
    assert!(d.read("Garden.md").contains("raised|the beds]]"));
    let from = ask(json!({ "do": "backlinks", "path": moved["path"] }));
    assert_eq!(from["notes"][0]["name"], "Garden");
    ask(json!({ "do": "undo" }));
    assert!(d.read("Garden.md").contains("[[Beds|the beds]]"));

    ask(json!({ "do": "trash", "path": "Garden.md" }));
    assert_eq!(d.read("Garden.md"), "");
    let gone = ask(json!({ "do": "save", "path": "Garden.md", "base": "x", "text": "x" }));
    assert_eq!((&gone["gone"], d.read("Garden.md")), (&json!(true), String::new()));
    ask(json!({ "do": "undo" }));
    assert!(d.read("Garden.md").contains("beans"));
    assert!(ask(json!({ "do": "read", "path": "../state/x.md" }))["error"].is_string());
    assert!(ask(json!({ "do": "trash", "path": "../state" }))["error"].is_string());
}

#[test]
fn tasks_and_todays_note() {
    let _turn = turn();
    let d = Dir::new("tasks");
    d.write("Templates/Daily.md", "# {{title}}\n");
    d.write("List.md", "\u{1f600}\n- [ ] water \u{1f4c5} 2020-01-02 \u{1f501} every day\n");
    d.open();
    let day = format!("Daily/{}.md", today().format("%Y-%m-%d"));
    ask(json!({ "do": "add", "text": "Buy soil" }));
    let said = ask(json!({ "do": "task", "text": "Call Ann @tomorrow" }));
    assert_eq!(said["path"], day.as_str());
    let text = d.read(&day);
    assert!(text.starts_with("# 20") && text.contains("- Buy soil"), "{text}");
    assert!(text.contains("- [ ] Call Ann \u{1f4c5} "), "{text}");

    let all = ask(json!({ "do": "tasks", "done": false }));
    let first = all["groups"][0]["tasks"][0].clone();
    assert_eq!((&first["text"], &first["late"]), (&json!("water"), &json!(true)));
    let mut tick = first.clone();
    (tick["do"], tick["done"]) = ("tick".into(), true.into());
    assert!(ask(tick.clone())["say"].as_str().unwrap().starts_with("Comes back"));
    assert!(d.read("List.md").contains("- [x] water"));
    // This line is not there any more.
    assert!(ask(tick)["error"].is_string());
    let names = ask(json!({ "do": "names", "text": "lis" }));
    assert_eq!(names["names"][0]["link"], "List");
}

#[test]
fn taps_lead_somewhere() {
    let _turn = turn();
    let d = Dir::new("taps");
    d.write("A.md", "x\n");
    d.write("B.md", "\u{1f600}\n\n## Part two\n");
    d.write("pic.png", "");
    d.open();
    let tap = |text: &str| ask(json!({ "do": "thing", "path": "A.md", "text": text, "at": 3 }));
    let to = tap("[[B#Part two]]");
    assert_eq!((&to["path"], &to["at"]), (&json!("B.md"), &json!(4)));
    assert_eq!(tap("[[Nothing]]")["missing"], "Nothing");
    assert_eq!(tap("https://example.org")["url"], "https://example.org");
    assert_eq!(tap("  #some/tag")["search"], "tag:some/tag");
    assert!(tap("![[pic.png]]")["file"].as_str().unwrap().ends_with("/pic.png"));
    let found = ask(json!({ "do": "search", "text": "part" }));
    assert_eq!(found["notes"][0]["lines"][0]["marks"], json!([[0, 4]]));
}

#[test]
fn a_phone_and_a_server_have_the_same_notes() {
    let _turn = turn();
    let (phone, home) = (Dir::new("phone"), Dir::new("home"));
    home.write("From home.md", "hello");
    phone.write("From the phone.md", "hi");
    let (root, state) = (home.0.join("notes"), home.0.join("state"));
    let key = own_key(&state, false).unwrap();
    let server = Server::start(&root, &state, false, key.clone(), 0, |_| ()).unwrap();
    let address = format!("127.0.0.1:{}", server.port);
    phone.open();
    let other = "7Q4K-M2XD";
    let bad = ask(json!({ "do": "connect", "address": address, "key": other }));
    assert!(bad["error"].is_string());
    let good = ask(json!({ "do": "connect", "address": address, "key": key.to_string() }));
    assert_eq!(good["address"], address.as_str(), "{good}");

    let until = |what: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        while !what() {
            assert!(Instant::now() < end, "{}", ask(json!({ "do": "status" })));
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    // Both have files, so somebody has to agree.
    until(&|| !ask(json!({ "do": "status" }))["ask"].is_null());
    ask(json!({ "do": "reply" }));
    until(&|| phone.read("From home.md") == "hello" && home.read("From the phone.md") == "hi");
    home.write("From home.md", "hello again");
    until(&|| phone.read("From home.md") == "hello again");

    // What was written last is sent when the program is left, or by the job after that.
    phone.write("Last.md", "bye");
    ask(json!({ "do": "leave", "seconds": 10 }));
    until(&|| home.read("Last.md") == "bye");
    home.write("Later.md", "news");
    let (root, state) = (phone.0.join("notes"), phone.0.join("state"));
    until(&|| {
        let done = ask(json!({ "do": "once", "root": root, "state": state }));
        assert!(done["error"].is_null(), "{done}");
        phone.read("Later.md") == "news"
    });
    assert!(phone.open()["address"].is_string());
    assert_eq!(ask(json!({ "do": "disconnect" }))["state"], "off");
}
