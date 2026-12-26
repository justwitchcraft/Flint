//! Turns formulas that pages describe with MathML into LaTeX.

use crate::html::{attr, below, text_of};
use htmd::node::Node;

/// Signs and the commands for them. Those from the second list have space around them.
const SIGNS: [(char, &str); 62] = [
    ('\u{3b1}', "alpha"),
    ('\u{3b2}', "beta"),
    ('\u{3b3}', "gamma"),
    ('\u{3b4}', "delta"),
    ('\u{3b5}', "varepsilon"),
    ('\u{3f5}', "epsilon"),
    ('\u{3b6}', "zeta"),
    ('\u{3b7}', "eta"),
    ('\u{3b8}', "theta"),
    ('\u{3d1}', "vartheta"),
    ('\u{3b9}', "iota"),
    ('\u{3ba}', "kappa"),
    ('\u{3bb}', "lambda"),
    ('\u{3bc}', "mu"),
    ('\u{3bd}', "nu"),
    ('\u{3be}', "xi"),
    ('\u{3c0}', "pi"),
    ('\u{3c1}', "rho"),
    ('\u{3c3}', "sigma"),
    ('\u{3c4}', "tau"),
    ('\u{3c5}', "upsilon"),
    ('\u{3c6}', "varphi"),
    ('\u{3d5}', "phi"),
    ('\u{3c7}', "chi"),
    ('\u{3c8}', "psi"),
    ('\u{3c9}', "omega"),
    ('\u{393}', "Gamma"),
    ('\u{394}', "Delta"),
    ('\u{398}', "Theta"),
    ('\u{39b}', "Lambda"),
    ('\u{39e}', "Xi"),
    ('\u{3a0}', "Pi"),
    ('\u{3a3}', "Sigma"),
    ('\u{3a6}', "Phi"),
    ('\u{3a8}', "Psi"),
    ('\u{3a9}', "Omega"),
    ('\u{221e}', "infty"),
    ('\u{2202}', "partial"),
    ('\u{2207}', "nabla"),
    ('\u{2205}', "emptyset"),
    ('\u{210f}', "hbar"),
    ('\u{2113}', "ell"),
    ('\u{211d}', "mathbb{R}"),
    ('\u{2115}', "mathbb{N}"),
    ('\u{2124}', "mathbb{Z}"),
    ('\u{211a}', "mathbb{Q}"),
    ('\u{2102}', "mathbb{C}"),
    ('\u{2211}', "sum"),
    ('\u{220f}', "prod"),
    ('\u{222b}', "int"),
    ('\u{222c}', "iint"),
    ('\u{222e}', "oint"),
    ('\u{2200}', "forall"),
    ('\u{2203}', "exists"),
    ('\u{ac}', "neg"),
    ('\u{2026}', "ldots"),
    ('\u{22ef}', "cdots"),
    ('\u{22ee}', "vdots"),
    ('\u{22f1}', "ddots"),
    ('\u{27e8}', "langle"),
    ('\u{27e9}', "rangle"),
    ('\u{2225}', "|"),
];

const BETWEEN: [(char, &str); 46] = [
    ('+', "+"),
    ('-', "-"),
    ('\u{2212}', "-"),
    ('=', "="),
    ('<', "<"),
    ('>', ">"),
    ('\u{b1}', "\\pm"),
    ('\u{2213}', "\\mp"),
    ('\u{d7}', "\\times"),
    ('\u{f7}', "\\div"),
    ('\u{22c5}', "\\cdot"),
    ('\u{b7}', "\\cdot"),
    ('\u{2217}', "*"),
    ('\u{2218}', "\\circ"),
    ('\u{2264}', "\\le"),
    ('\u{2265}', "\\ge"),
    ('\u{2a7d}', "\\le"),
    ('\u{2a7e}', "\\ge"),
    ('\u{2260}', "\\ne"),
    ('\u{2248}', "\\approx"),
    ('\u{2243}', "\\simeq"),
    ('\u{2245}', "\\cong"),
    ('\u{223c}', "\\sim"),
    ('\u{2261}', "\\equiv"),
    ('\u{221d}', "\\propto"),
    ('\u{226a}', "\\ll"),
    ('\u{226b}', "\\gg"),
    ('\u{2208}', "\\in"),
    ('\u{2209}', "\\notin"),
    ('\u{2282}', "\\subset"),
    ('\u{2286}', "\\subseteq"),
    ('\u{2283}', "\\supset"),
    ('\u{222a}', "\\cup"),
    ('\u{2229}', "\\cap"),
    ('\u{2216}', "\\setminus"),
    ('\u{2227}', "\\land"),
    ('\u{2228}', "\\lor"),
    ('\u{2295}', "\\oplus"),
    ('\u{2297}', "\\otimes"),
    ('\u{2192}', "\\to"),
    ('\u{27f6}', "\\longrightarrow"),
    ('\u{2190}', "\\leftarrow"),
    ('\u{21a6}', "\\mapsto"),
    ('\u{21d2}', "\\Rightarrow"),
    ('\u{27f9}', "\\implies"),
    ('\u{21d4}', "\\iff"),
];

const FUNCTIONS: [&str; 24] = [
    "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh",
    "log", "ln", "lg", "exp", "lim", "max", "min", "sup", "inf", "det", "gcd", "dim",
];

/// Signs above or below something, and the commands that put them there.
const ACCENTS: [(char, &str); 12] = [
    ('\u{af}', "\\overline"),
    ('\u{203e}', "\\overline"),
    ('^', "\\hat"),
    ('\u{2c6}', "\\hat"),
    ('~', "\\tilde"),
    ('\u{2dc}', "\\tilde"),
    ('\u{2192}', "\\vec"),
    ('\u{20d7}', "\\vec"),
    ('\u{2d9}', "\\dot"),
    ('\u{a8}', "\\ddot"),
    ('\u{23de}', "\\overbrace"),
    ('\u{23df}', "\\underbrace"),
];

fn command(c: char) -> Option<&'static str> {
    SIGNS.iter().find(|s| s.0 == c).map(|s| s.1)
}

/// Adds a part to a formula, with a space where a command would run into it.
fn add(out: &mut String, new: &str) {
    let last = out.rsplit('\\').next().unwrap_or("");
    let open = out.contains('\\') && !last.is_empty() && last.chars().all(char::is_alphabetic);
    if open && new.starts_with(char::is_alphabetic) {
        out.push(' ');
    }
    out.push_str(new);
}

/// A part that a sign such as `^` is followed by.
fn group(s: &str) -> String {
    let single = s.chars().count() == 1;
    let word = s.strip_prefix('\\').is_some_and(|w| w.chars().all(char::is_alphabetic));
    if single || word { s.to_owned() } else { format!("{{{s}}}") }
}

/// What an exponent or an index belongs to.
fn base(s: &str) -> String {
    let word = s.strip_prefix('\\').unwrap_or(s).chars().all(char::is_alphanumeric);
    let plain =
        word || s.chars().count() < 2 || s.starts_with("\\math") && s.matches('{').count() == 1;
    if plain { s.to_owned() } else { format!("{{{s}}}") }
}

fn plain(n: &Node) -> String {
    let mut text = String::new();
    text_of(n, &mut text);
    // Signs that say how to read something but are not shown.
    let hidden = |c: char| ('\u{2060}'..='\u{2064}').contains(&c) || c == '\u{200b}';
    text.chars().filter(|c| !hidden(*c)).collect::<String>().trim().to_owned()
}

fn all(nodes: &[Node]) -> String {
    let mut out = String::new();
    for n in nodes {
        let one = latex(n);
        if n.tag_name() == Some("mo")
            && let Some(sign) = BETWEEN.iter().find(|b| one == b.1).map(|b| b.1)
        {
            // Without something before it, it is a sign and not an operation.
            let first = out.is_empty() || out.ends_with(['(', '[', ' ', ',', '{', '|']);
            let gap = if first { "" } else { " " };
            out += &format!("{gap}{sign}");
            let binds = first && matches!(sign, "+" | "-");
            if !binds {
                out.push(' ');
            }
            continue;
        }
        add(&mut out, &one);
    }
    out.trim().to_owned()
}

/// Brackets around something tall have to grow with it.
fn row(nodes: &[Node]) -> String {
    let ends = |n: Option<&Node>, signs: &str| {
        let sign = n.filter(|n| n.tag_name() == Some("mo")).map(plain)?;
        (sign.chars().count() == 1 && signs.contains(&sign)).then_some(sign)
    };
    if nodes.len() > 2
        && let (Some(a), Some(b)) = (ends(nodes.first(), "([{|"), ends(nodes.last(), ")]}|"))
    {
        let inner = all(&nodes[1..nodes.len() - 1]);
        if ["\\frac", "\\sum", "\\int", "\\prod", "\\begin"].iter().any(|t| inner.contains(t)) {
            let sign = |s: String| if "{}".contains(&s) { format!("\\{s}") } else { s };
            return format!("\\left{} {inner} \\right{}", sign(a), sign(b));
        }
    }
    all(nodes)
}

pub fn latex(n: &Node) -> String {
    let nodes: Vec<Node> = below(n).into_iter().filter(|c| c.tag_name().is_some()).collect();
    let part = |k: usize| nodes.get(k).map(latex).unwrap_or_default();
    let sign = |k: usize| nodes.get(k).map(plain).unwrap_or_default();
    match n.tag_name().unwrap_or("") {
        "mi" | "mn" => {
            let text = plain(n);
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => match command(c) {
                    Some(name) => format!("\\{name}"),
                    None if attr(n, "mathvariant") == "bold" => format!("\\mathbf{{{c}}}"),
                    None => text,
                },
                (Some(c), Some(_)) if c.is_alphabetic() => {
                    if FUNCTIONS.contains(&text.as_str()) {
                        format!("\\{text}")
                    } else {
                        format!("\\mathrm{{{text}}}")
                    }
                }
                _ => text,
            }
        }
        "mo" => {
            let text = plain(n);
            let mut chars = text.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                return if FUNCTIONS.contains(&text.as_str()) { format!("\\{text}") } else { text };
            };
            match c {
                '{' | '}' | '%' | '#' | '&' | '$' => format!("\\{c}"),
                '\u{2032}' => "'".to_owned(),
                _ => match (BETWEEN.iter().find(|b| b.0 == c), command(c)) {
                    (Some(b), _) => b.1.to_owned(),
                    (_, Some(name)) => format!("\\{name}"),
                    _ => text,
                },
            }
        }
        "mtext" | "ms" => {
            let text = plain(n);
            if text.is_empty() { "\\ ".to_owned() } else { format!("\\text{{{text}}}") }
        }
        "mspace" => {
            let wide = attr(n, "width");
            match wide.strip_suffix("em").and_then(|w| w.parse::<f32>().ok()).unwrap_or(0.0) {
                w if w > 1.9 => "\\qquad".to_owned(),
                w if w > 0.9 => "\\quad".to_owned(),
                _ => String::new(),
            }
        }
        "msup" => match part(1).as_str() {
            "'" => part(0) + "'",
            up => format!("{}^{}", base(&part(0)), group(up)),
        },
        "msub" => format!("{}_{}", base(&part(0)), group(&part(1))),
        "msubsup" | "munderover" => {
            format!("{}_{}^{}", base(&part(0)), group(&part(1)), group(&part(2)))
        }
        tag @ ("mover" | "munder") => {
            let (inner, mark) = (part(0), sign(1));
            let accent = mark.chars().next().filter(|_| mark.chars().count() == 1);
            let accent = accent.and_then(|c| ACCENTS.iter().find(|a| a.0 == c));
            let limits = ["\\sum", "\\prod", "\\int", "\\lim", "\\max", "\\min", "\\sup", "\\inf"];
            match accent {
                Some((_, name)) if tag == "mover" || *name == "\\underbrace" => {
                    format!("{name}{{{inner}}}")
                }
                _ if tag == "munder" && limits.contains(&inner.as_str()) => {
                    format!("{inner}_{}", group(&part(1)))
                }
                _ => {
                    let name = if tag == "mover" { "overset" } else { "underset" };
                    format!("\\{name}{{{}}}{{{inner}}}", part(1))
                }
            }
        }
        "mfrac" if attr(n, "linethickness").starts_with('0') => {
            format!("\\genfrac{{}}{{}}{{0pt}}{{}}{{{}}}{{{}}}", part(0), part(1))
        }
        "mfrac" => format!("\\frac{{{}}}{{{}}}", part(0), part(1)),
        "msqrt" => format!("\\sqrt{{{}}}", all(&nodes)),
        "mroot" => format!("\\sqrt[{}]{{{}}}", part(1), part(0)),
        "mfenced" => {
            let edge = |name, or: &str| {
                let sign = n.attr(name).map_or_else(|| or.to_owned(), |v| v.to_string());
                if "{}".contains(&sign) && !sign.is_empty() { format!("\\{sign}") } else { sign }
            };
            let parts: Vec<String> = nodes.iter().map(latex).collect();
            format!("{}{}{}", edge("open", "("), parts.join(", "), edge("close", ")"))
        }
        "mtable" => {
            let cells = |row: &Node| {
                let cells = below(row).into_iter().filter(|c| c.tag_name() == Some("mtd"));
                cells.map(|c| latex(&c)).collect::<Vec<_>>()
            };
            let rows: Vec<Vec<String>> = nodes.iter().map(cells).collect();
            // Equations below each other meet at their signs.
            let relation =
                |s: &String| ["=", "<", ">", "\\le", "\\ge"].iter().any(|r| s.starts_with(r));
            let even = rows.iter().any(|r| r.get(1).is_some_and(relation));
            let kind = if even { "aligned" } else { "matrix" };
            let rows: Vec<String> = rows.iter().map(|r| r.join(" & ")).collect();
            format!("\\begin{{{kind}}} {} \\end{{{kind}}}", rows.join(" \\\\ "))
        }
        "semantics" => part(0),
        "annotation" | "annotation-xml" | "none" | "mprescripts" => String::new(),
        _ => row(&nodes),
    }
}

#[cfg(test)]
mod tests {
    use crate::html::to_markdown;

    fn tex(math: &str) -> String {
        let md = to_markdown(&format!("<b>x</b> <math>{math}</math>")).unwrap();
        let tex = md.strip_prefix("**x** $").and_then(|s| s.strip_suffix('$')).unwrap();
        // It has to be something that can be shown.
        assert!(crate::math::parses(tex), "{tex}");
        tex.to_owned()
    }

    #[test]
    fn formulas_become_latex() {
        let square = "<msup><mi>x</mi><mrow><mn>2</mn></mrow></msup>";
        assert_eq!(
            tex(&format!(
                "<mrow><mi>a</mi>{square}<mo>+</mo><mi>b</mi><mi>x</mi><mo>=</mo><mn>0</mn></mrow>"
            )),
            "ax^2 + bx = 0"
        );
        let root = format!(
            "<mi>x</mi><mo>=</mo><mfrac><mrow><mo>\u{2212}</mo><mi>b</mi><mo>\u{b1}</mo>\
             <msqrt>{square}<mo>\u{2212}</mo><mn>4</mn><mi>a</mi><mi>c</mi></msqrt></mrow>\
             <mrow><mn>2</mn><mi>a</mi></mrow></mfrac>"
        );
        assert_eq!(tex(&root), "x = \\frac{-b \\pm \\sqrt{x^2 - 4ac}}{2a}");
        assert_eq!(
            tex("<mi>\u{3b1}</mi><mi>x</mi><mi>sin</mi><mo>\u{2061}</mo><mi>\u{3b8}</mi>"),
            "\\alpha x\\sin\\theta"
        );
        assert_eq!(
            tex(
                "<munderover><mo>\u{2211}</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow><mi>n</mi></munderover><msub><mi>a</mi><mi>i</mi></msub>"
            ),
            "\\sum_{i = 1}^na_i"
        );
        assert_eq!(
            tex("<mrow><mo>(</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo>)</mo></mrow>"),
            "\\left( \\frac{1}{2} \\right)"
        );
        assert_eq!(
            tex(
                "<mover><mi>v</mi><mo>\u{2192}</mo></mover><mtext>if</mtext><msup><mi>f</mi><mo>\u{2032}</mo></msup>"
            ),
            "\\vec{v}\\text{if}f'"
        );
        assert_eq!(
            tex(
                "<mtable><mtr><mtd><mn>1</mn></mtd><mtd><mn>0</mn></mtd></mtr><mtr><mtd><mn>0</mn></mtd><mtd><mn>1</mn></mtd></mtr></mtable>"
            ),
            "\\begin{matrix} 1 & 0 \\\\ 0 & 1 \\end{matrix}"
        );
        assert_eq!(
            tex(
                "<mtable><mtr><mtd><mi>x</mi></mtd><mtd><mo>=</mo><mn>1</mn><mspace width='2em'/></mtd></mtr></mtable>"
            ),
            "\\begin{aligned} x & = 1\\qquad \\end{aligned}"
        );
    }
}
