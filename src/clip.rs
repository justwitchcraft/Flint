//! Text with formatting in the clipboard. The window itself only knows plain text.

#[cfg(not(test))]
pub use real::{html, put};

#[cfg(not(test))]
mod real {
    use std::sync::{Mutex, PoisonError, mpsc};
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

    /// Copies something in two versions. Returns false if there is no clipboard.
    pub fn put(html: String, text: String) -> bool {
        /// On some systems, what was copied is gone together with this.
        static KEPT: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
        let (answer, answers) = mpsc::channel();
        thread::spawn(move || {
            let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
            if kept.is_none() {
                *kept = arboard::Clipboard::new().ok();
            }
            let done = kept.as_mut().map(|c| c.set().html(html, Some(text)));
            let _ = answer.send(matches!(done, Some(Ok(()))));
        });
        answers.recv_timeout(4 * PATIENCE).unwrap_or(false)
    }
}

/// Tests have a clipboard of their own and leave the real one alone.
#[cfg(test)]
pub use pretend::{HTML, TEXT, html, put};

#[cfg(test)]
mod pretend {
    use std::cell::RefCell;

    thread_local! {
        pub static HTML: RefCell<Option<String>> = const { RefCell::new(None) };
        pub static TEXT: RefCell<String> = const { RefCell::new(String::new()) };
    }

    pub fn put(html: String, text: String) -> bool {
        HTML.with(|h| *h.borrow_mut() = Some(html));
        TEXT.with(|t| *t.borrow_mut() = text);
        true
    }

    pub fn html() -> Option<String> {
        HTML.with(|h| h.borrow().clone())
    }
}
