//! Colors for code blocks, one line at a time. Small on purpose: it knows words, strings,
//! numbers and comments, not grammars.

use crate::theme::Palette;
use eframe::egui::Color32;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Token {
    Plain,
    Comment,
    Text,
    Number,
    Keyword,
    Type,
    Call,
    Symbol,
    Added,
    Removed,
}

impl Token {
    pub fn color(self, p: &Palette) -> Color32 {
        match self {
            Token::Plain => p.text,
            Token::Comment => p.faint,
            Token::Text | Token::Added => p.green,
            Token::Number => p.amber,
            Token::Keyword => p.accent,
            Token::Type | Token::Call => p.blue,
            Token::Symbol => p.muted,
            Token::Removed => p.red,
        }
    }
}

/// What a line leaves open for the next one: a comment or a long string, by its closing sign.
pub type Carry = Option<(&'static str, Token)>;

struct Lang {
    names: &'static str,
    /// Signs that start a comment up to the end of the line.
    line: &'static [&'static str],
    /// Pairs that may span lines.
    long: &'static [(&'static str, &'static str, Token)],
    quotes: &'static str,
    words: &'static str,
}

const C_COMMENT: (&str, &str, Token) = ("/*", "*/", Token::Comment);

const LANGS: &[Lang] = &[
    Lang {
        names: "rust rs",
        line: &["//"],
        long: &[C_COMMENT],
        quotes: "\"",
        words: "as async await break const continue crate dyn else enum extern false fn for if impl \
            in let loop match mod move mut pub ref return self Self static struct super trait true \
            type unsafe use where while",
    },
    Lang {
        names: "python py",
        line: &["#"],
        long: &[("\"\"\"", "\"\"\"", Token::Text), ("'''", "'''", Token::Text)],
        quotes: "\"'",
        words: "and as assert async await break class continue def del elif else except False \
            finally for from global if import in is lambda match case None nonlocal not or pass \
            raise return self True try while with yield",
    },
    Lang {
        names: "javascript js jsx typescript ts tsx mjs vue svelte",
        line: &["//"],
        long: &[C_COMMENT, ("`", "`", Token::Text)],
        quotes: "\"'",
        words: "abstract as async await break case catch class const continue debugger declare \
            default delete do else enum export extends false finally for from function get if \
            implements import in instanceof interface let new null of private protected public \
            readonly return set static super switch this throw true try type typeof undefined var \
            void while yield",
    },
    Lang {
        names: "mermaid",
        line: &["%%"],
        long: &[],
        quotes: "\"",
        words: "accDescr accTitle activate actor alt and architecture-beta as autonumber \
            block-beta box branch C4Context checkout cherry-pick class classDef classDiagram \
            click commit critical dateFormat deactivate direction else end erDiagram flowchart \
            gantt gitGraph graph journey kanban linkStyle loop merge mindmap namespace note opt \
            packet-beta par participant pie quadrantChart radar-beta rect requirementDiagram \
            sankey-beta section sequenceDiagram state stateDiagram stateDiagram-v2 style subgraph \
            timeline title treemap-beta xychart-beta",
    },
    Lang {
        names: "json jsonc json5",
        line: &["//"],
        long: &[C_COMMENT],
        quotes: "\"'",
        words: "true false null",
    },
    Lang {
        names: "c h cpp c++ cc hpp cxx objc arduino glsl hlsl",
        line: &["//"],
        long: &[C_COMMENT],
        quotes: "\"'",
        words: "auto bool break case catch char class const constexpr continue default delete do \
            double else enum explicit extern false float for friend goto if inline int long \
            namespace new noexcept nullptr operator override private protected public register \
            return short signed sizeof static struct switch template this throw true try typedef \
            typename union unsigned using virtual void volatile while #include #define #ifdef \
            #ifndef #endif #if #else #pragma",
    },
    Lang {
        names: "java kotlin kt scala groovy dart csharp cs c#",
        line: &["//"],
        long: &[C_COMMENT, ("\"\"\"", "\"\"\"", Token::Text)],
        quotes: "\"'",
        words: "abstract as async await base bool boolean break byte case catch char class const \
            continue data def default do double else enum extends false final finally float for \
            foreach fun if implements import in instanceof int interface internal is lateinit let \
            long namespace new null object open operator out override package private protected \
            public readonly record return sealed short static string super switch this throw \
            throws trait true try val var void when where while with yield",
    },
    Lang {
        names: "go golang",
        line: &["//"],
        long: &[C_COMMENT, ("`", "`", Token::Text)],
        quotes: "\"'",
        words: "bool break byte case chan const continue default defer else error fallthrough false \
            float64 for func go goto if import int int64 interface map nil package range return \
            rune select string struct switch true type uint var",
    },
    Lang {
        names: "swift zig",
        line: &["//"],
        long: &[C_COMMENT, ("\"\"\"", "\"\"\"", Token::Text)],
        quotes: "\"",
        words: "as async await break case catch class comptime const continue defer do else enum \
            errdefer error export extension false fileprivate fn for func guard if import in init \
            inline inout internal is let nil null orelse private protocol pub public return self \
            static struct super switch test throw throws true try undefined union var where while",
    },
    Lang {
        names: "bash sh zsh shell fish console terminal",
        line: &["#"],
        long: &[],
        quotes: "\"'",
        words: "alias break case cd continue do done echo elif else end esac eval exec exit export \
            false fi for function if in local printf read return select set shift source sudo then \
            trap true unset until while",
    },
    Lang {
        names: "ruby rb elixir ex exs crystal julia jl r",
        line: &["#"],
        long: &[],
        quotes: "\"'",
        words: "alias and begin break case class def defmodule defp do else elsif end ensure false \
            fn for function if import in include library module next nil not or raise require \
            rescue return self struct super then true unless until use using when where while with \
            yield TRUE FALSE NULL",
    },
    Lang {
        names: "php",
        line: &["//", "#"],
        long: &[C_COMMENT],
        quotes: "\"'",
        words: "abstract array as break case catch class const continue default do echo else elseif \
            extends false final finally fn for foreach function global if implements include \
            instanceof interface match namespace new null private protected public require return \
            static switch this throw trait true try use var while yield",
    },
    Lang {
        names: "sql postgres postgresql mysql sqlite plsql",
        line: &["--"],
        long: &[C_COMMENT],
        quotes: "'\"",
        words: "add all alter and as asc begin between by case cast check column commit constraint \
            create cross default delete desc distinct drop else end exists false foreign from full \
            group having if in index inner insert into is join key left like limit not null offset \
            on or order outer primary references returning right rollback select set table then \
            transaction true union unique update using values view when where with",
    },
    Lang {
        names: "lua haskell hs ada elm",
        line: &["--"],
        long: &[("--[[", "]]", Token::Comment), ("{-", "-}", Token::Comment)],
        quotes: "\"'",
        words: "and break case class data deriving do else elseif end false for function goto if \
            import in infixl infixr instance let local module newtype nil not of or otherwise \
            qualified repeat return then true type until where while",
    },
    Lang {
        names: "yaml yml toml ini conf cfg properties env dockerfile docker makefile make cmake nix \
            gitignore desktop systemd hyprland kdl",
        line: &["#"],
        long: &[],
        quotes: "\"'",
        words: "true false null yes no on off FROM RUN CMD COPY ADD ENV ARG WORKDIR EXPOSE \
            ENTRYPOINT VOLUME USER LABEL AS let in with rec inherit if then else import include \
            ifeq ifdef endif define export",
    },
    Lang {
        names: "css scss sass less",
        line: &["//"],
        long: &[C_COMMENT],
        quotes: "\"'",
        words: "@media @import @keyframes @font-face @supports @mixin @include @use @extend \
            !important var calc auto none inherit initial unset",
    },
    Lang {
        names: "html xml svg xhtml",
        line: &[],
        long: &[("<!--", "-->", Token::Comment)],
        quotes: "\"'",
        words: "",
    },
    Lang { names: "latex tex", line: &["%"], long: &[], quotes: "", words: "" },
    Lang {
        names: "clojure clj lisp scheme el racket asm nasm",
        line: &[";"],
        long: &[],
        quotes: "\"",
        words: "def defn defmacro defun define fn if let lambda loop when cond do nil true false ns \
            require mov push pop call ret jmp add sub cmp lea xor",
    },
];

fn find(lang: &str) -> Option<&'static Lang> {
    LANGS.iter().find(|l| l.names.split_whitespace().any(|n| n == lang))
}

/// Splits a line into colored pieces. `carry` is what the previous line left open.
pub fn tokens(line: &str, lang: &str, carry: &mut Carry) -> Vec<(Range<usize>, Token)> {
    let mut out: Vec<(Range<usize>, Token)> = Vec::new();
    let mut push = |r: Range<usize>, t: Token| match out.last_mut() {
        Some((last, x)) if *x == t && last.end == r.start => last.end = r.end,
        _ if !r.is_empty() => out.push((r, t)),
        _ => {}
    };
    if matches!(lang, "diff" | "patch") {
        let t = match line.as_bytes().first() {
            Some(b'+') => Token::Added,
            Some(b'-') => Token::Removed,
            Some(b'@') => Token::Keyword,
            _ => Token::Plain,
        };
        push(0..line.len(), t);
        return out;
    }
    let Some(l) = find(lang) else {
        push(0..line.len(), Token::Plain);
        return out;
    };
    let markup = l.names.starts_with("html");
    let sql = l.names.starts_with("sql");
    let tex = l.names.starts_with("latex");
    let mut i = 0;
    if let Some((close, t)) = *carry {
        match line.find(close) {
            Some(p) => {
                i = p + close.len();
                push(0..i, t);
                *carry = None;
            }
            None => {
                push(0..line.len(), t);
                return out;
            }
        }
    }
    'next: while i < line.len() {
        let rest = &line[i..];
        for (open, close, t) in l.long {
            if let Some(body) = rest.strip_prefix(open) {
                match body.find(close) {
                    Some(p) => {
                        let len = open.len() + p + close.len();
                        push(i..i + len, *t);
                        i += len;
                    }
                    None => {
                        push(i..line.len(), *t);
                        *carry = Some((close, *t));
                        i = line.len();
                    }
                }
                continue 'next;
            }
        }
        let before = line[..i].chars().next_back();
        // `#` inside a word, as in `a#b` or `$#`, is not a comment.
        let free = before.is_none_or(|c| c.is_whitespace() || ";(){}[],".contains(c));
        if l.line.iter().any(|c| rest.starts_with(c) && (free || c.len() > 1)) {
            push(i..line.len(), Token::Comment);
            break;
        }
        let c = rest.chars().next().unwrap_or(' ');
        if l.quotes.contains(c) {
            let mut escaped = false;
            let end = rest.char_indices().skip(1).find(|(_, x)| {
                let stop = !escaped && *x == c;
                escaped = !escaped && *x == '\\';
                stop
            });
            let len = end.map_or(c.len_utf8(), |(p, x)| p + x.len_utf8());
            push(i..i + len, if end.is_some() { Token::Text } else { Token::Plain });
            i += len;
            continue;
        }
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let prefixed = "@#!\\".contains(c) && rest[1..].starts_with(|x: char| x.is_alphabetic());
        if word(c) || prefixed {
            let start = usize::from(prefixed);
            let end = rest[start..].find(|x| !word(x)).map_or(rest.len(), |e| e + start);
            let w = &rest[..end];
            let after = rest[end..].chars().next();
            let known =
                l.words.split_whitespace().any(|k| k == w || sql && k.eq_ignore_ascii_case(w));
            let t = if c.is_ascii_digit() {
                Token::Number
            } else if markup {
                // The name right after `<` or `</` is a tag.
                if matches!(before, Some('<' | '/')) { Token::Keyword } else { Token::Plain }
            } else if known || prefixed && c != '!' {
                Token::Keyword
            } else if tex {
                Token::Plain
            } else if after == Some('(')
                || after == Some('!') && rest[end + 1..].starts_with(['(', '['])
            {
                Token::Call
            } else if c.is_uppercase()
                || l.names.starts_with("yaml") && matches!(after, Some(':' | '='))
            {
                Token::Type
            } else {
                Token::Plain
            };
            push(i..i + end, t);
            i += end;
            continue;
        }
        let len = c.len_utf8();
        push(i..i + len, if c.is_whitespace() { Token::Plain } else { Token::Symbol });
        i += len;
    }
    out
}

/// Finds out what a line leaves open, without looking at the rest of it.
pub fn follow(line: &str, lang: &str, carry: &mut Carry) {
    let relevant = match carry {
        Some((close, _)) => line.contains(*close),
        None => find(lang).is_some_and(|l| l.long.iter().any(|p| line.contains(p.0))),
    };
    if relevant {
        tokens(line, lang, carry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(line: &str, lang: &str) -> Vec<(String, Token)> {
        let found = tokens(line, lang, &mut None).into_iter();
        found.map(|(r, t)| (line[r].trim().to_owned(), t)).filter(|x| !x.0.is_empty()).collect()
    }

    #[test]
    fn words_strings_numbers_and_comments() {
        let want = [
            ("let", Token::Keyword),
            ("x", Token::Plain),
            ("=", Token::Symbol),
            ("foo", Token::Call),
            ("(", Token::Symbol),
            ("\"a\\\"b\"", Token::Text),
            (",", Token::Symbol),
            ("10", Token::Number),
            (");", Token::Symbol),
            ("// done", Token::Comment),
        ];
        let got = list("let x = foo(\"a\\\"b\", 10); // done", "rust");
        assert_eq!(got, want.map(|(a, b)| (a.to_owned(), b)));
        assert_eq!(list("&'a str", "rust")[1], ("a str".into(), Token::Plain));
        assert_eq!(list("SELECT id", "sql")[0].1, Token::Keyword);
        assert_eq!(list("+ new", "diff"), [("+ new".into(), Token::Added)]);
        assert_eq!(list("let x", "nonsense"), [("let x".into(), Token::Plain)]);
        assert_eq!(list("echo $# # n", "sh").last(), Some(&("# n".into(), Token::Comment)));
    }

    #[test]
    fn comments_and_strings_span_lines() {
        let mut carry = None;
        tokens("a /* b", "c", &mut carry);
        assert!(carry.is_some());
        assert_eq!(tokens("still", "c", &mut carry), [(0..5, Token::Comment)]);
        assert_eq!(tokens("*/ int", "c", &mut carry).len(), 3);
        assert!(carry.is_none());
        tokens("x = \"\"\"doc", "py", &mut carry);
        assert_eq!(carry, Some(("\"\"\"", Token::Text)));
    }

    #[test]
    fn every_byte_is_kept_in_order() {
        let text =
            "fn \u{17c}\u{f3}\u{142}w() { '\n \"\u{105}\n/* x\n\n*/ `y` #[z] @a !b \\c <d/> 1.5e3";
        for l in LANGS {
            let lang = l.names.split_whitespace().next().unwrap();
            let mut carry = None;
            for line in text.split('\n') {
                let all: String =
                    tokens(line, lang, &mut carry).into_iter().map(|t| &line[t.0]).collect();
                assert_eq!(all, line, "{lang}");
            }
        }
    }
}
