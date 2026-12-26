//! What a device has to know to talk to a server. Whoever has the key can read and change the
//! notes, and nobody else can.

use super::shelf::digest;
use std::fmt;

/// Digits and letters that are not mistaken for each other.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// How many of them are random. This is far too many to try them all.
const RANDOM: usize = 26;
/// How many follow to notice typing mistakes.
const CHECK: usize = 2;

#[derive(Clone, PartialEq, Eq)]
pub struct Key(String);

impl Key {
    pub fn random() -> std::io::Result<Self> {
        let mut bytes = [0; RANDOM];
        getrandom::fill(&mut bytes)?;
        Ok(Self(bytes.iter().map(|b| char::from(LETTERS[usize::from(b % 32)])).collect()))
    }

    /// Reads what somebody typed, with or without dashes. Says what is wrong with it otherwise.
    pub fn read(text: &str) -> Result<Self, String> {
        let plain = |c: char| match c.to_ascii_uppercase() {
            'I' | 'L' => '1',
            'O' => '0',
            c => c,
        };
        let there = |c: &char| !c.is_whitespace() && *c != '-';
        let letters: String = text.chars().filter(there).map(plain).collect();
        if let Some(c) = letters.chars().find(|c| !c.is_ascii() || !LETTERS.contains(&(*c as u8))) {
            return Err(format!("A key has no {c} in it"));
        }
        let long = letters.len();
        if long != RANDOM + CHECK {
            return Err(format!("A key has {} letters and digits, not {long}", RANDOM + CHECK));
        }
        let (random, check) = letters.split_at(RANDOM);
        let key = Self(random.to_owned());
        (key.check() == check).then_some(key).ok_or("There is a typing mistake in the key".into())
    }

    fn check(&self) -> String {
        let sum: [u8; 32] = digest(&[b"flint key check", self.0.as_bytes()]);
        sum[..CHECK].iter().map(|b| char::from(LETTERS[usize::from(b % 32)])).collect()
    }

    /// Tells servers apart, and gives nothing away about the key.
    pub fn mark(&self) -> String {
        let sum = digest(&[b"flint server", self.0.as_bytes()]);
        sum[..10].iter().map(|b| format!("{b:02x}")).collect()
    }

    /// What both sides have to know when they meet. It never leaves the device.
    pub fn secret(&self) -> [u8; 32] {
        digest(&[b"flint sync", self.0.as_bytes()])
    }
}

/// In groups that are easy to read out and to type.
impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let all: Vec<char> = self.0.chars().chain(self.check().chars()).collect();
        let groups: Vec<String> = all.chunks(4).map(|g| g.iter().collect()).collect();
        f.write_str(&groups.join("-"))
    }
}

/// Keys must not end up in messages about something else.
impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Key")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_can_be_typed() {
        let key = Key::random().unwrap();
        let shown = key.to_string();
        assert_eq!((shown.len(), shown.matches('-').count()), (34, 6));
        assert_eq!(Key::read(&shown), Ok(key.clone()));
        assert_eq!(Key::read(&format!(" {} ", shown.to_lowercase().replace('-', " "))), Ok(key));
        // Letters that look like digits are what they look like.
        let zeros = Key("0".repeat(RANDOM));
        assert_eq!(Key::read(&zeros.to_string().replacen("0000", "oOoO", 1)), Ok(zeros));
        assert_ne!(Key::random().unwrap(), Key::random().unwrap());
    }

    #[test]
    fn typing_mistakes_are_noticed() {
        let shown = Key("7Q4KM2XD9RTA0VWE7Q4KM2XD9R".into()).to_string();
        let wrong = |text: &str| Key::read(text).unwrap_err();
        assert_eq!(wrong(&shown[..31]), "A key has 28 letters and digits, not 25");
        assert_eq!(wrong(&shown.replacen('7', "?", 1)), "A key has no ? in it");
        assert_eq!(wrong(&shown.replacen('7', "8", 1)), "There is a typing mistake in the key");
        assert_eq!(wrong(&shown.replacen("7Q", "Q7", 1)), "There is a typing mistake in the key");
        assert!(wrong("").contains("not 0"));
        assert_eq!(format!("{:?}", Key("X".into())), "Key");
    }
}
