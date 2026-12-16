# req2plantuml

Turns controlled-English requirements into PlantUML sequence diagrams and renders them to SVG in-process with [plantuml-rs](https://github.com/bjornharrtell/plantuml-rs) (pure Rust: no Java, no Graphviz). Participants are limited to your own `dhaneshkk/*` repos, so a diagram can't include a service that doesn't exist. [lemmalog](https://github.com/dhaneshkk/lemmalog) is used in two optional ways:

* **Lint (feature `lemmalog`):** requirements become Datalog facts with provenance, and rule packs find design errors with proof trees.
* **Second reader (feature `reader`; feature `gliner` for the real model):** lemmalog's `RelationBackend`, `NegEx` and a `TableLinker` built from the registry read the paraphrases the rule parser can't.

```
cargo build --release                                  # core + SVG rendering (plantuml-rs)
cargo build --release --no-default-features            # core only (serde_json), no renderer
cargo build --release --features reader                # + lint/why/watch + second reader (fixtures)
cargo build --release --features gliner                # + real GLiNER (ONNX Runtime loaded at run time)

req2plantuml convert examples/vg360_ppe_alert.req -o out/ppe.puml --svg out/ppe.svg
req2plantuml render  out/ppe.puml -o out/ppe.svg
req2plantuml check   out/ppe.puml examples/vg360_ppe_alert.req
req2plantuml lint    examples/*.req [--why] [--coverage] [--no-vg360] [--rules FILE] [--fail-on violation]
req2plantuml why     examples/vg360_fire_gas.req R7.1
req2plantuml watch   examples/*.req
req2plantuml convert examples/reader_demo.req --reader fixture:examples/reader_fixture.tsv
req2plantuml eval    examples/gold.tsv [--reader SPEC]                  # line-level multiclass MCC
req2plantuml eval    examples/gold_spans.tsv --spans [--reader SPEC]    # span-level MCC (lemmalog gold format)
req2plantuml constraints list examples/reader_demo.req --reader fixture:examples/reader_fixture.tsv
req2plantuml constraints approve examples/reader_demo.req R6 --participant Panel --by Dhanesh
req2plantuml serve   --addr 0.0.0.0:8088                                # /v1/chat/completions (+ svg, lint, needs_human, proposed_constraints)
```

`--reader` is either `fixture:FILE` (scripted backend for tests and CI) or `gliner[:MODEL_DIR]`. The model directory and ONNX Runtime are found as in lemmalog (`LEMMALOG_GLINER_DIR`, `ORT_DYLIB_PATH`, `~/.lemmalog`). `--reader-threshold` defaults to 0.5 until the first span-level MCC run on real documents.

## Grammar
One requirement per line, ID first. Arrow kinds: verbs like `returns`/`acknowledges` draw a reply, verbs like `publishes`/`streams`/`notifies` draw an async arrow, and `X reads Y from Z` reverses the direction. `If…: / Otherwise: / End.` becomes `alt`, `For each / Repeat` becomes `loop`, `Optionally` becomes `opt`, and `In parallel: / Meanwhile:` becomes `par`. `Note on P: …` adds a note. `Constraint on P: read-only; kept 2 months; under 1000 ms` adds a note and constraint facts.

## Agreement rules (second reader)
1. If both readers agree, the arrow is drawn.
2. If only the rule parser reads the line, it is drawn.
3. If only the reader reads it, above the threshold, it is drawn and marked `' via=gliner conf=…`.
4. If the readers disagree on sender or receiver, or on a kind the rule parser took from an explicit verb, the line goes to **NEEDS HUMAN** and nothing is drawn.
5. Negated or hedged lines are never drawn: "never writes to", "might send" and "if …" all go to NEEDS HUMAN.

A negated write such as "Bridge never writes to the F&G panel" becomes a **proposed** `read_only` constraint. Proposals change no lint result until approved with `constraints approve`. Approvals are stored in `constraints.approved` with approver and date.

## Rule packs (`rules/`)
| Pack | Rules |
|---|---|
| `core.dl` | `read_only` (violation), `orphan_reply` (violation), `no_else`, `kind_clash` (warnings) |
| `vg360.dl` | F&G/ESD panel read-only everywhere; `unsealed_alert`: every broker alert needs evidence sent to Vesdb in the same block or branch |
| `coverage.dl` (`--coverage`) | `unused`: a registry repo in no diagram |

## Gate and proofs
Every output passes four checks: blocks are balanced, every requirement ID appears exactly once, every arrow connects listed participants, and plantuml-rs renders it. plantuml-core is used with `default-features = false`: sequence diagrams need no Graphviz layout, which keeps the EPL-2.0 `graphviz-pure` crate out and the build MIT-only. The server's reply also carries the SVG. `lean/Req2PlantUml.lean` (kernel only, v4.31.0) contains these theorems: `emit_balanced`, `emit_traced`, `facts_roundtrip`, `linked_or_rejected`, `blocked_never_drawn`, `disputed_not_emitted`, `explicit_kind_kept`, `accepted_from_a_reader`.

## lemmalog
Pinned to lemmalog `3b60da8` (PR #21: `X \= "c"` holds against a not-yet-interned symbol; Lean v4.31.0). Bump the `rev` in `Cargo.toml` deliberately, with lemmalog's obligations check green.
