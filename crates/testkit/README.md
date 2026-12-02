# nanopdf-testkit

Synthetic PDF fixtures: **one way to write the bytes, so tests differ only where they mean to.**

- **Layer:** test support (`Class::Testkit` in `xtask/src/layers.rs`). A dev-dependency only, never
  compiled into the product.
- **No workspace dependencies**, deliberately. The crates at the bottom of the layering (`cos`,
  `geom`, `filters`, `crypt`, `arlington`) can use it in their own tests without a cycle, which is
  also why it hands back bytes rather than a parsed `Document`.

## Fixture construction

The builder writes object numbers, byte offsets, a classic cross-reference table
and a trailer. Each test supplies the object bodies that exercise its target
behavior. Centralizing the PDF envelope keeps those fixtures consistent.

## API

```rust
use nanopdf_testkit::Pdf;

let bytes = Pdf::new()
    .version("1.4")                                        // default 1.7
    .obj("<< /Type /Catalog /Pages 2 0 R >>")              // becomes 1 0 R
    .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
    .obj("<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>")
    .stream("", b"BT /F1 12 Tf (hi) Tj ET")                // /Length computed
    .trailer_entry("/Info 5 0 R")
    .build();
```

Objects are numbered from 1 in the order they are added, all at generation 0; the trailer always
names `1 0 R` as `/Root` and carries the right `/Size`. `next_obj()` gives the number the next
object will get, for forward references. `stream_obj(dict, data)` builds a stream body on its own,
for callers that assemble their object list first.

## Fixture stability

The serializer-equivalence regression checks output bytes across PDF versions and
trailer variations. Changing fixture construction must preserve the bytes used by
its tests so that they continue to exercise the intended inputs.

An empty stream dictionary emits `<< /Length N >>`.

Tests for malformed or unusual cross-reference tables should write their own
bytes. This builder is for fixtures whose PDF envelope is scaffolding for another
behavior.
