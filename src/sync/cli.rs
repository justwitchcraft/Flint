//! Syncing from the terminal: `flint serve`, `flint connect` and `flint sync`.

use super::client::{Client, News, Question, Reply, call, device};
use super::key::Key;
use super::link::Link;
use super::run::claim;
use super::server::{Server, own_address, own_key};
use super::shelf::SOON;
use super::wire::PORT;
use crate::common::many;
use chrono::Local;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;
use std::sync::Arc;

/// Where another device finds this computer.
pub fn own_place(port: u16) -> String {
    let host = own_address().unwrap_or_else(device);
    match port {
        PORT => host,
        _ if host.contains(':') => format!("[{host}]:{port}"),
        _ => format!("{host}:{port}"),
    }
}

/// Offers a folder until the program ends.
pub fn serve(
    root: &Path,
    state: Option<&Path>,
    history: bool,
    port: u16,
    new_key: bool,
) -> Result<(), String> {
    let folder = |e: io::Error| format!("{}: {e}", root.display());
    if !root.exists() {
        std::fs::create_dir_all(root).map_err(folder)?;
        println!("Made the folder {}", root.display());
    }
    let state = state.ok_or("There is no place to keep the key. Is HOME set?")?;
    let key = own_key(state, new_key).map_err(|e| format!("The key cannot be written: {e}"))?;
    let shown = io::stdout().is_terminal();
    let tell = move |what: &str| match shown {
        true => println!("{}  {what}", Local::now().format("%H:%M")),
        // Whatever keeps this adds the time itself.
        false => println!("{what}"),
    };
    let server = Server::start(root, state, history, key.clone(), port, tell).map_err(folder)?;
    let files = many(server.count(), "file");
    if let Some(why) = server.trouble() {
        return Err(why);
    }
    let place = own_place(server.port);
    println!("Flint offers {} ({files}) to your other devices.\n", root.display());
    println!("  Address  {place}");
    if shown {
        println!("  Key      {key}\n");
        println!("There, open Settings, Sync, or run: flint connect {place}");
        println!("Ctrl+C ends this.\n");
    } else {
        // Logs are read by more people than the key is for.
        println!("  Key      in {}", state.join("server/key").display());
    }
    loop {
        std::thread::park();
    }
}

fn asked(question: &str) -> String {
    print!("{question} ");
    let _ = io::stdout().flush();
    let mut answer = String::new();
    let _ = io::stdin().lock().read_line(&mut answer);
    answer.trim().to_owned()
}

/// What came out of comparing two folders.
pub fn said(news: &News) -> String {
    let mut out = Vec::new();
    for (n, what) in [
        (news.received, "received"),
        (news.sent, "sent"),
        (news.joined, "joined"),
        (news.moved.len(), "renamed here"),
        (news.trashed.len(), "moved to the trash here"),
        (news.removed, "renamed or removed on the server"),
    ] {
        if n > 0 {
            out.push(format!("{} {what}", many(n, "file")));
        }
    }
    let mut text = if out.is_empty() { "Nothing is new".to_owned() } else { out.join(", ") };
    for (path, copy) in &news.doubled {
        let (path, copy) = (path.display(), copy.display());
        text += &format!("\n{path} was changed on two devices. The other version is {copy}");
    }
    for (path, why) in &news.problems {
        text += &format!("\nLeft alone: {path}. {why}");
    }
    text
}

/// Says what has to be decided, and what the answers do.
pub fn explained(question: &Question) -> String {
    match *question {
        Question::First { here, there, same, different } => {
            let mut text = format!(
                "{} here and {} on the server are not on the other side yet.",
                many(here, "file"),
                many(there, "file")
            );
            if same > 0 {
                text += &format!(
                    " {} the same.",
                    if same == 1 { "1 is".into() } else { format!("{same} are") }
                );
            }
            if different > 0 {
                let are =
                    if different == 1 { "1 is".to_owned() } else { format!("{different} are") };
                text += &format!(" {are} different: they are joined, or both versions stay.");
            }
            text
        }
        Question::Gone { here, there, of } => {
            let (n, place) = if there > 0 { (there, "here") } else { (here, "on the server") };
            format!("{n} of {} are gone {place}.", many(of, "file"))
        }
    }
}

/// Asks somebody at the terminal. There is no answer if nobody is there or they want neither.
fn decide(question: &Question, yes: bool) -> Option<Reply> {
    let text = explained(question);
    let first = matches!(question, Question::First { .. });
    if yes && first {
        return Some(Reply::Go);
    }
    println!("{text}");
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return None;
    }
    if first {
        let answer = asked("Join both folders? Nothing gets lost. [y/N]").to_lowercase();
        return answer.starts_with('y').then_some(Reply::Go);
    }
    let ask = "Remove them on the other side as well, or bring them back? [remove/back/N]";
    match asked(ask).to_lowercase().chars().next() {
        Some('r') => Some(Reply::Go),
        Some('b') => Some(Reply::Back),
        _ => None,
    }
}

/// Compares a folder with its server until both are the same.
fn compare(client: &mut Client, yes: bool) -> Result<News, String> {
    let shown = io::stderr().is_terminal();
    let show = |done: usize, all: usize| {
        if shown && all > 20 {
            eprint!("\r{done} of {all}  ");
        }
    };
    let (mut all, mut reply, mut waited) = (News::default(), None, 0);
    loop {
        let turn = client.round(reply.take(), &show);
        all.add(client.news());
        let turn = turn.map_err(|e| e.to_string())?;
        if turn.on {
            continue;
        }
        if shown {
            eprint!("\r");
        }
        if let Some(question) = &turn.ask {
            reply = decide(question, yes);
            if reply.is_none() {
                return Err("Nothing was removed or replaced".into());
            }
        } else if turn.soon && waited < 3 {
            // Another program has just written a file, here or on the server.
            waited += 1;
            std::thread::sleep(SOON);
        } else {
            client.remember();
            if turn.soon {
                let why = "Files that other programs are still writing are left for the next time";
                eprintln!("{why}");
            }
            return Ok(all);
        }
    }
}

/// Connects a folder to a server and gets what is there.
pub fn connect(
    root: &Path,
    state: Option<&Path>,
    history: bool,
    address: &str,
    key: Option<&str>,
    yes: bool,
) -> Result<(), String> {
    let state = state.ok_or("There is no place to keep the key. Is HOME set?")?;
    let key = match (key, Link::load(state)) {
        (Some(key), _) => key.to_owned(),
        (None, None) => asked("Key of the server:"),
        // It may only have another address now.
        (None, Some(old)) => match asked("Key of the server, or Enter for the same as before:") {
            key if key.is_empty() => old.key.to_string(),
            key => key,
        },
    };
    let link = Link::new(address, &key)?;
    let (_, _, folder) = call(&link, &device()).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let Some(_claim) = claim(state).map_err(|e| e.to_string())? else {
        return Err("Flint is open with this folder. Connect it there, in the settings".into());
    };
    println!("Connected to \"{folder}\" at {}", link.address);
    let mut client = Client::open(root, state, link.clone(), history, Arc::default())
        .map_err(|e| format!("{}: {e}", root.display()))?;
    let news = compare(&mut client, yes)?;
    link.save(state).map_err(|e| format!("The key cannot be written: {e}"))?;
    println!("{}", said(&news));
    println!("{} stays in sync while Flint is open. \"flint sync\" does it once.", root.display());
    Ok(())
}

/// Compares a folder with its server once.
pub fn sync(root: &Path, state: Option<&Path>, history: bool, quiet: bool) -> Result<(), String> {
    let link = state.and_then(Link::load);
    let (Some(state), Some(link)) = (state, link) else {
        return Err(format!("{} has no server. Try: flint connect", root.display()));
    };
    let Some(_claim) = claim(state).map_err(|e| e.to_string())? else {
        if !quiet {
            println!("Flint is open and takes care of this folder");
        }
        return Ok(());
    };
    let mut client = Client::open(root, state, link, history, Arc::default())
        .map_err(|e| format!("{}: {e}", root.display()))?;
    let news = compare(&mut client, false)?;
    if !quiet {
        println!("{}", said(&news));
    }
    Ok(())
}

/// Forgets the server of a folder. All files stay where they are.
pub fn disconnect(root: &Path, state: Option<&Path>) -> Result<(), String> {
    let Some(state) = state.filter(|s| Link::load(s).is_some()) else {
        return Err(format!("{} has no server", root.display()));
    };
    let Some(_claim) = claim(state).map_err(|e| e.to_string())? else {
        return Err("Flint is open with this folder. Disconnect it there, in the settings".into());
    };
    Link::forget(state).map_err(|e| e.to_string())?;
    println!("{} is on its own again. All files stay here and on the server.", root.display());
    Ok(())
}

/// Whether some word is meant as a key and not as a folder.
pub fn like_a_key(word: &str) -> bool {
    Key::read(word).is_ok()
        || word.len() > 20
            && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ' ')
}
