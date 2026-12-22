import Mathlib.Tactic

namespace Geometry

section Points

variable (n : Nat)

structure Point where
  x : Nat
  y : Nat
deriving Repr

inductive Tree where
  | leaf : Tree
  | node : Tree → Tree → Tree

end Points

theorem add_zero' (n : Nat) : n + 0 = n := by
  induction n with
  | zero => rfl
  | succ k ih =>
    simp

theorem swap (a b : Nat) : a + b = b + a := by
  rw [Nat.add_comm]

def double (n : Nat) : Nat :=
  match n with
  | 0 => 0
  | k + 1 =>
    double k + 2

def pred : Nat → Nat
  | 0 => 0
  | n + 1 => n

def inc := fun x =>
  x + 1

def withAux : Nat := aux 3
where
  aux (n : Nat) : Nat := n

instance : Inhabited Point where
  default := { x := 0, y := 0 }

def main : IO Unit := do
  IO.println "hello"
  IO.println "world"

def pick (b : Bool) : Nat :=
  if b then
    1
  else
    2

def pair : Nat × Nat :=
  (1,
    2)

def xs : List Nat := [
  1,
  2
]

theorem typed_by : True := by
--                            ^ 2 eof
  trivial

structure Typed where
--                   ^ 2 eof
  a : Nat

inductive Color where
--                   ^ 2 eof
  | red
  | green
--       ^ 2 eof

def typedMatch (n : Nat) : Nat :=
--                                ^ 2 eof
  match n with
--            ^ 2 eof
  | 0 =>
--      ^ 4 eof
    1
  | _ => 2

def typedFun := fun x =>
--                      ^ 2 eof
  x

def typedDo : IO Unit := do
--                         ^ 2 eof
  pure ()

def typedWhere : Nat := helper
where
--   ^ 2 eof
  helper : Nat := 1

namespace Inner
--             ^ 0 eof

def typedParen : Nat := (1 +
--                          ^ 2
  2)

end Inner

theorem and_swap (p q : Prop) (hp : p) (hq : q) : q ∧ p := by
  constructor
  · exact hq
  · intro
    exact hp

theorem nested (a : Nat) : a = a := by
  have h : a = a := by
    rfl
--     ^ 4
  exact h

theorem cases_ex (n : Nat) : True := by
  cases n with
  | zero => trivial
  | succ m =>
    trivial

/-- A documented definition,
  whose second line is the comment's own. -/
def documented : Nat := 1

class Shape (α : Type) where
  area : α → Nat

structure Point3 extends Point where
  z : Nat

def origin : Point := {
  x := 0,
  y := 0
}

def both : Nat × Nat := ⟨1,
  2⟩

def swapPair : Nat × Nat → Nat × Nat := fun
  | (a, b) => (b, a)

/- A block comment
     keeps its own indentation. -/

def loop : IO Unit := do
  for i in [1, 2] do
    IO.println i
--              ^ 4
  IO.println "done"

mutual
def isEven : Nat → Bool
  | 0 => true
  | n + 1 => isOdd n
def isOdd : Nat → Bool
  | 0 => false
  | n + 1 => isEven n
end

def elseIf (n : Nat) : Nat :=
  if n = 0 then
    0
  else if n = 1 then
    1
  else
    2

theorem longSig (a b : Nat)
  (h : a = b) : b = a := by
  exact h.symm

-- A term continued on the next line gets no indentation of its own: in a bullet or an
-- alternative the grammar can't tell a continued application from the next tactic.
-- exact foo
--     bar

end Geometry
