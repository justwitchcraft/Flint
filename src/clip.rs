//! Reads the formatted version of what was copied. The window only hands over plain text.

#[cfg(not(test))]
pub use real::html;

#[cfg(not(test))]
mod real {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    /// How long the program that something was copied in has to answer.
    const PATIENCE: Duration = Duration::from_millis(500);

    /// More than this is pasted without its formatting.
    const LARGEST: usize = 8 << 20;

    pub fn html() -> Option<String> {
        let (answer, answers) = mpsc::channel();
        thread::spawn(move || {
            let html = arboard::Clipboard::new().and_then(|mut c| c.get().html());
            let _ = answer.send(html.ok());
        });
        answers.recv_timeout(PATIENCE).ok().flatten().filter(|h| h.len() < LARGEST)
    }
}

/// Tests have a clipboard of their own and leave the real one alone.
#[cfg(test)]
pub use pretend::{HTML, html};

#[cfg(test)]
mod pretend {
    use std::cell::RefCell;

    thread_local! {
        pub static HTML: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    pub fn html() -> Option<String> {
        HTML.with(|h| h.borrow().clone())
    }
}
