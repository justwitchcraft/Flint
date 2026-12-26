A bit of everything. `Ctrl+E` switches between writing and reading, and `Ctrl+Shift+E` shows the source. #guide

## Text

**Bold**, *italic*, ~~removed~~, ==marked== and `code`. A web link: https://commonmark.org. Water is H<sub>2</sub>O, and some claims need a source.[^1]

## Math

$a^2 + b^2 = c^2$ in a line, or on lines of its own:

$$
\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}
$$

## Lists

1. First
2. Second
    - Nested point
    - Another, see [[Welcome#Try this]]

## Callouts

> [!warning]- Folded by default
> Click the title to open it.

> [!question] Is this a quote?
> Yes, with a title and a color.

> A plain quote.

## Diagrams

```mermaid
flowchart LR
    A[Idea] --> B{Useful?}
    B -- yes --> C[Note]
    B -- no --> D[Trash]
    C --> E[Link it]
```

## Other notes

`![[Name]]` shows another note in this one, and a `query` block shows what a search finds. Both are always up to date, and tasks can be ticked right here:

```query
task-todo: path:Projects/Seeds
```

## Code

```rust
fn main() {
    // Notes stay on your disk.
    println!("Hello, {}!", "Flint");
}
```

[^1]: The source itself. It can be anywhere in the note.
