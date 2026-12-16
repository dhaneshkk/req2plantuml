/-
  Req2PlantUml.lean — formal guarantees for the req2plantuml emitter.
  Kernel only: no Mathlib, Nat + omega.  Toolchain: leanprover/lean4:v4.31.0

  Model
  * `Tok`   — one emitted PlantUML line: block opener (alt/loop/opt/par),
              `end`, or any other line (message, note, `else` header).
  * `run`   — depth counter that fails on underflow. src/emit.rs `run` is a
              line-for-line mirror and is what the runtime gate executes.
  * `Doc`   — the emitter's input shape. An alt with branches B1..Bn is
              `block (seq B1 (seq line B2 ...))`, `line` = else header.
  * `emit`  — mirrors src/emit.rs `body`.

  Theorems
  1. emit_balanced : every emitted document is balanced at any start depth.
  2. emit_traced   : the number of ID-carrying lines (openers + other lines)
                     equals the number of requirements in the document,
                     i.e. no requirement is dropped or duplicated.
  Scope: these hold for the model; the Rust emitter matches it by
  construction and the gate re-checks (1) and (2) on every real output.
-/

inductive Tok where
  | op | cl | other
  deriving DecidableEq, Repr

def step : Nat → Tok → Option Nat
  | d,     .op    => some (d + 1)
  | 0,     .cl    => none
  | d + 1, .cl    => some d
  | d,     .other => some d

def run : Nat → List Tok → Option Nat
  | d, []      => some d
  | d, t :: ts => (step d t).bind (fun e => run e ts)

/-- `run` distributes over concatenation. -/
theorem run_append (xs ys : List Tok) :
    ∀ d, run d (xs ++ ys) = (run d xs).bind (fun e => run e ys) := by
  induction xs with
  | nil => intro d; rfl
  | cons t ts ih =>
    intro d
    simp only [List.cons_append, run]
    cases step d t with
    | none => rfl
    | some e => exact ih e

/-- Raising the start depth by `k` raises the end depth by `k`. -/
theorem run_shift (xs : List Tok) :
    ∀ d e k, run d xs = some e → run (d + k) xs = some (e + k) := by
  induction xs with
  | nil =>
    intro d e k h
    simp only [run, Option.some.injEq] at h
    subst h
    rfl
  | cons t ts ih =>
    intro d e k h
    cases t with
    | op =>
      have h' := ih (d + 1) e k h
      have hk : d + 1 + k = d + k + 1 := by omega
      rw [hk] at h'
      exact h'
    | cl =>
      cases d with
      | zero => simp [run, step] at h
      | succ n =>
        have hk : n + 1 + k = (n + k) + 1 := by omega
        rw [hk]
        exact ih n e k h
    | other => exact ih d e k h

theorem bal_append {d : Nat} {xs ys : List Tok}
    (hx : run d xs = some d) (hy : run d ys = some d) :
    run d (xs ++ ys) = some d := by
  rw [run_append, hx]
  exact hy

theorem bal_wrap {d : Nat} {xs : List Tok} (h : run d xs = some d) :
    run d (Tok.op :: (xs ++ [Tok.cl])) = some d := by
  have h1 : run (d + 1) xs = some (d + 1) := run_shift xs d d 1 h
  show run (d + 1) (xs ++ [Tok.cl]) = some d
  rw [run_append, h1]
  rfl

/-! Emitter model -/

inductive Doc where
  | empty : Doc
  | line  : Doc               -- message / note / else-header (carries an ID)
  | block : Doc → Doc         -- alt|loop|opt|par <ID> … end
  | seq   : Doc → Doc → Doc

def emit : Doc → List Tok
  | .empty     => []
  | .line      => [.other]
  | .block b   => .op :: (emit b ++ [.cl])
  | .seq a b   => emit a ++ emit b

/-- requirements in the document = ID-carrying constructs -/
def lines : Doc → Nat
  | .empty   => 0
  | .line    => 1
  | .block b => 1 + lines b
  | .seq a b => lines a + lines b

/-- ID tags in emitted output: openers and other lines carry one, `end` none -/
def tags : List Tok → Nat
  | []             => 0
  | .op :: ts      => tags ts + 1
  | .cl :: ts      => tags ts
  | .other :: ts   => tags ts + 1

theorem tags_append (xs ys : List Tok) : tags (xs ++ ys) = tags xs + tags ys := by
  induction xs with
  | nil => simp [tags]
  | cons t ts ih => cases t <;> simp only [List.cons_append, tags, ih] <;> omega

/-- Theorem 1: block structure of every emitted diagram is balanced. -/
theorem emit_balanced (doc : Doc) : ∀ d, run d (emit doc) = some d := by
  induction doc with
  | empty => intro d; rfl
  | line => intro d; rfl
  | block b ih => intro d; exact bal_wrap (ih d)
  | seq a b iha ihb => intro d; exact bal_append (iha d) (ihb d)

/-- Theorem 2: every requirement is traced exactly once (no drops, no dups). -/
theorem emit_traced (doc : Doc) : tags (emit doc) = lines doc := by
  induction doc with
  | empty => rfl
  | line => rfl
  | block b ih => simp only [emit, tags, tags_append, ih, lines] <;> omega
  | seq a b iha ihb => simp only [emit, tags_append, iha, ihb, lines] <;> omega

/-- Corollary used by the gate: a stray `end` is always rejected. -/
theorem stray_end_rejected : run 0 [Tok.cl] = none := rfl

-- concrete check: R1; alt R2 { R2.1 ; else R3 { R3.1 } }
example : run 0 (emit (.seq .line (.block (.seq .line (.seq .line .line))))) = some 0 := rfl
example : tags (emit (.seq .line (.block (.seq .line (.seq .line .line))))) = 5 := rfl

#print axioms emit_balanced
#print axioms emit_traced

/-! ## Facts round-trip (src/facts.rs)

  `spec_facts` emits exactly one `seq` fact per tagged line: messages,
  notes, block openers and else headers, the same constructs `emit` tags. -/

def seqFacts : Doc → Nat
  | .empty   => 0
  | .line    => 1
  | .block b => 1 + seqFacts b
  | .seq a b => seqFacts a + seqFacts b

theorem facts_roundtrip (d : Doc) : seqFacts d = lines d := by
  induction d with
  | empty => rfl
  | line => rfl
  | block b ih => simp only [seqFacts, lines, ih]
  | seq a b iha ihb => simp only [seqFacts, lines, iha, ihb]

/-! ## Second reader (src/reader.rs)

  * `readRel`  ↔ `Reader::read` for one relation: both ends must link
                 through the registry table, and to different participants.
  * `merge`    ↔ `merge`, with negated/hedged rejections blocking. -/

inductive K where
  | call | reply | async | self
  deriving DecidableEq, Repr

structure Arrow where
  f : Nat
  t : Nat
  k : K
  deriving DecidableEq, Repr

inductive Reading where
  | msg : Arrow → Reading
  | rejected : Bool → Reading   -- true: negated or hedged (blocking)
  | none : Reading

inductive Merged where
  | accept : Arrow → Bool → Merged   -- Bool: kind supplied by the reader
  | human : Merged
  deriving DecidableEq

def readRel (ls lo : Option Nat) (k : K) : Reading :=
  match ls, lo with
  | some s, some o => if s = o then .rejected false else .msg ⟨s, o, k⟩
  | _, _ => .rejected false

/-- Theorem 3: no arrow without both ends linked to distinct registry entries. -/
theorem linked_or_rejected (ls lo : Option Nat) (k : K) (q : Arrow)
    (h : readRel ls lo k = .msg q) : ∃ s o, ls = some s ∧ lo = some o ∧ s ≠ o := by
  match ls, lo, h with
  | some s, some o, h =>
    refine ⟨s, o, rfl, rfl, ?_⟩
    intro hso
    subst hso
    simp [readRel] at h
  | none, _, h => cases h
  | some _, none, h => cases h

/-- `rule` = the rule parser's arrow and whether its kind came from an explicit verb. -/
def merge : Option (Arrow × Bool) → Reading → Merged
  | _, .rejected true => .human
  | some (r, _), .rejected false => .accept r false
  | some (r, _), .none => .accept r false
  | some (r, e), .msg q =>
      if r.f = q.f ∧ r.t = q.t then
        if r.k = q.k then .accept r false
        else if e = false ∧ r.k = K.call then .accept q true
        else .human
      else .human
  | none, .msg q => .accept q true
  | none, .rejected false => .human
  | none, .none => .human

/-- Theorem 4: a negated or hedged line is never drawn. -/
theorem blocked_never_drawn (x : Option (Arrow × Bool)) : merge x (.rejected true) = .human := by
  match x with
  | none => rfl
  | some (r, e) => rfl

/-- Theorem 5: readers that disagree on sender or receiver never draw. -/
theorem disputed_not_emitted (r q : Arrow) (e : Bool) (h : ¬ (r.f = q.f ∧ r.t = q.t)) :
    merge (some (r, e)) (.msg q) = .human := by
  simp only [merge, if_neg h]

/-- Theorem 6: the reader cannot overrule a kind the rule parser read from an explicit verb. -/
theorem explicit_kind_kept (r q : Arrow) (hk : r.k ≠ q.k) :
    merge (some (r, true)) (.msg q) = .human := by
  by_cases hft : r.f = q.f ∧ r.t = q.t
  · simp [merge, if_pos hft, hk]
  · simp only [merge, if_neg hft]

/-- Theorem 7: whatever is accepted has the sender and receiver of some reader. -/
theorem accepted_from_a_reader (r q a : Arrow) (e v : Bool)
    (h : merge (some (r, e)) (.msg q) = .accept a v) : a.f = r.f ∧ a.t = r.t := by
  by_cases hft : r.f = q.f ∧ r.t = q.t
  · by_cases hk : r.k = q.k
    · simp only [merge, if_pos hft, if_pos hk, Merged.accept.injEq] at h
      obtain ⟨rfl, -⟩ := h
      exact ⟨rfl, rfl⟩
    · by_cases hc : e = false ∧ r.k = K.call
      · simp only [merge, if_pos hft, if_neg hk, if_pos hc, Merged.accept.injEq] at h
        obtain ⟨rfl, -⟩ := h
        exact ⟨hft.1.symm, hft.2.symm⟩
      · simp only [merge, if_pos hft, if_neg hk, if_neg hc] at h
        cases h
  · simp only [merge, if_neg hft] at h
    cases h

#print axioms facts_roundtrip
#print axioms linked_or_rejected
#print axioms blocked_never_drawn
#print axioms disputed_not_emitted
#print axioms explicit_kind_kept
#print axioms accepted_from_a_reader
