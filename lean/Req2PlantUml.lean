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
