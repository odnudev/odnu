# OSC 7501 conformance cases

Language-neutral test cases for the
[Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status),
revision 0.4, from [termstate](https://github.com/linyiru/termstate) at
[c960166](https://github.com/linyiru/termstate/tree/c96016687b4613fddc9a213477910795f0f5ba37/spec-tests),
copied unchanged under the MIT license in `LICENSE-MIT`. `SPEC.lock` holds the hash of
the spec text they were written against. termstate's
[interpretations](https://github.com/linyiru/termstate/blob/c96016687b4613fddc9a213477910795f0f5ba37/docs/interpretations.md)
say how they read the places where the spec leaves room.

| File | Cases | What they check |
|---|---|---|
| `parse.json` | 145 | One report's body, read into a record, or discarded |
| `scan.json` | 21 | A terminal's output, with the reports in it |
| `store.json` | 19 | Reports and events, and the records a terminal keeps |

The tests at the end of `src/status.rs` run 176 of them, and Odnu gives the cases'
answer in all but 2:

- **Left out, 6 in `parse.json`:** they read a terminal's reply to the probe. Odnu is
  the terminal: it answers the probe and never reads a reply.
- **Left out, 3 in `store.json`:** they keep fewer than 256 records. Odnu keeps 256,
  which "full cap of 256" checks.
- **Another answer, 2 in `store.json`:** they keep `idle` records at a prompt or an
  exit. Odnu drops them, as the spec allows, and as the case "drop idle policy" does.
  The tests check that this is the only difference.
