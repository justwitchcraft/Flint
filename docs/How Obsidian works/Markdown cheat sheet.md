---
tags: [obsidian, reference, markdown]
---
**TLDR:** standard Markdown, plus wikilinks, embeds, callouts, highlights, tags and comments.

| Type this | You get |
|:--|:--|
| `# Title` to `###### Title` | Headings, levels 1 to 6 |
| `**bold**` `*italic*` | **bold** *italic* |
| `~~gone~~` `==marked==` | ~~gone~~ ==marked== |
| `- item` or `1. item` | A list |
| `- [ ] task` `- [x] done` | A checklist |
| `> text` | A quote |
| `---` | A divider |
| `[text](https://example.com)` | A web link |
| `[^1]` and `[^1]: text` | A footnote |
| `%%text%%` | A hidden comment |
| `$x^2$` | Math |

# Checklist

- [x] Done
- [ ] Not done
    - [ ] Nested

# Callout

> [!tip] Pick a type
> Start a quote with `[!note]`, `[!tip]`, `[!warning]` or another type.

> [!note]- Folded
> A minus after the type starts it closed. A plus starts it open.

# Properties

Properties go between two `---` lines at the very top of a note:

```yaml
---
tags: [idea, work]
status: draft
---
```

More: [Basic formatting](https://obsidian.md/help/syntax), [Obsidian Flavored Markdown](https://obsidian.md/help/obsidian-flavored-markdown), [Callouts](https://obsidian.md/help/callouts), [Properties](https://obsidian.md/help/properties)
