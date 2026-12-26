---
title: A short tour
tags: [demo, editor]
aliases:
  - Tour
---
# Everything at once

Plain text with **bold**, *italic*, ~~gone~~, ==marked==, `code`, H<sub>2</sub>O and x<sup>2</sup>, <kbd>Ctrl</kbd> and $a^2$.
Links go to [[Garden]], [[Nowhere]], [[Garden#Beds|the beds]], [a page](https://example.org) and #tag/nested.

## Lists

- First, with a longer line of text that has to wrap at some point because it does not fit in the width of the column
	- Nested
		- Deeper
			- And deeper still
- Second

1. One
2. Two
	1. Two and a half
10. Ten

- [ ] Open task
- [x] Finished task with **bold**
- [/] Half done
- [-] Cancelled
- [!] Important
- [?] Unsure
	- [ ] Nested task

### Quotes and callouts

> A quote with *emphasis*
> over two lines
> > and one inside

> [!tip] Try this
> Callouts hold any text, even lists:
> - one
> - two

> [!warning]- Folded
> hidden text

> [!note]
> Without a title

## Blocks

```rust
/// Adds one.
fn next(x: u32) -> u32 {
    x + 1 // simple
}
```

| Plant | Height | Price |
|:------|:------:|------:|
| Basil | 30 cm  |  4,50 |
| **Tomato** and a bit more text | 120 cm | [[Garden]] |

---

$$
\int_0^1 x^2 \, dx
$$

![[photo.png|200]]

![[Garden]]

Text with a footnote[^1] and an ending.

[^1]: The footnote itself.
