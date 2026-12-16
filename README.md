# req2plantuml

Turns controlled-English requirements into PlantUML sequence diagrams. Participants are limited to your own `dhaneshkk/*` repos (onvif-rs, tamserve-boxes, muti-modal, iogp-runtime, rumqtt, modbus-mqtt-bridge, test1_vesdb, test_digitaltwin, test_clifford, …), so a diagram can't include a service that doesn't exist.

```
cargo build --release
req2plantuml convert examples/vg360_ppe_alert.req -o out/ppe.puml
req2plantuml check   out/ppe.puml examples/vg360_ppe_alert.req      # gate a hand- or LLM-edited .puml
req2plantuml eval    examples/gold.tsv                              # multiclass MCC of the classifier
req2plantuml serve   --addr 0.0.0.0:8088                            # OpenAI-compatible /v1/chat/completions
cargo build --release --features llm
req2plantuml draft   prose.txt --endpoint http://host/v1/chat/completions --model qwen -o out.puml
req2plantuml registry                                               # participants + grammar card
```

## Grammar (one requirement per line, ID first)

| Line | PlantUML |
|---|---|
| `R1. Camera streams frame to Detector.` | `Camera ->> Detector` (publishes/emits/streams/notifies are async) |
| `R2. Detector returns boxes to Cascade.` | `Detector --> Cascade` (returns/replies/acknowledges are replies) |
| `R3. Bridge reads gas level from the F&G panel.` | `Panel -> Bridge` (receives/reads/gets … from reverses the arrow) |
| `R4. Cascade fuses boxes with the colour frame.` | self-call |
| `R5. If <cond>:` … `R6. Otherwise:` … `End.` | `alt` / `else` / `end` |
| `For each / Repeat / While / Up to N:` | `loop` |
| `Optionally … : / If enabled:` | `opt` |
| `In parallel:` … `Meanwhile:` … `End.` | `par` / `else` |
| `R9. Note on Vesdb: kept 2 months.` | `note over` |

## Gate (runs on every output, including LLM drafts)
1. **Balance:** `alt/loop/opt/par` and `end` must be properly nested. Lean: `emit_balanced`.
2. **Traceability:** every requirement ID appears exactly once. Lean: `emit_traced`.
3. **Closed world:** every arrow endpoint must be a declared participant.

Edit `BUILTIN` in `src/registry.rs`, or pass `--registry file`, to add repos.
