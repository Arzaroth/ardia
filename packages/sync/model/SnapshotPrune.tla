---- MODULE SnapshotPrune ----
EXTENDS Naturals, FiniteSets, TLC

CONSTANTS Devices, MaxSeq, MaxSnaps, IdleRemovesSnapshots

ASSUME /\ MaxSeq \in Nat \ {0}
       /\ MaxSnaps \in Nat \ {0}
       /\ IdleRemovesSnapshots \in BOOLEAN

VARIABLES folder, published, written, vv, extra, taken, known, pending

vars == <<folder, published, written, vv, extra, taken, known, pending>>

Seqs == 1 .. MaxSeq
LogIds == Devices \X Seqs
Vectors == [Devices -> 0 .. MaxSeq]
NoVector == [d \in Devices |-> 0]
Counts == 0 .. (IF MaxSeq > MaxSnaps THEN MaxSeq ELSE MaxSnaps)

Files == [kind : {"log", "snap"}, dev : Devices, n : Counts, vv : Vectors, has : SUBSET LogIds]

LogFile(d, s) == [kind |-> "log", dev |-> d, n |-> s, vv |-> NoVector, has |-> {}]
SnapFile(d, n, v, h) == [kind |-> "snap", dev |-> d, n |-> n, vv |-> v, has |-> h]

Top(base, ex) ==
  CHOOSE t \in base .. MaxSeq : (\A i \in base + 1 .. t : i \in ex) /\ t + 1 \notin ex

Marked(v, ex, s) ==
  IF s <= v
  THEN [vv |-> v, extra |-> ex]
  ELSE LET all == ex \cup {s}
           top == Top(v, all)
       IN [vv |-> top, extra |-> {x \in all : x > top}]

Raised(v, ex, s) ==
  IF s <= v
  THEN [vv |-> v, extra |-> ex]
  ELSE LET rest == {x \in ex : x > s}
           top == Top(s, rest)
       IN [vv |-> top, extra |-> {x \in rest : x > top}]

Dominates(v, w) == \A e \in Devices : w[e] <= v[e]

RetiredBy(files, keep, v, withSnapshots) ==
  {f \in files :
     /\ f /= keep
     /\ \/ f.kind = "log" /\ f.n <= v[f.dev]
        \/ withSnapshots /\ f.kind = "snap" /\ Dominates(v, f.vv)}

KnownSnapshots(d) == {f \in known[d] : f.kind = "snap"}

OwnSnapshots(d) == {f \in KnownSnapshots(d) : f.dev = d}

NewestOwn(d) == CHOOSE f \in OwnSnapshots(d) : \A g \in OwnSnapshots(d) : g.n <= f.n

Init ==
  /\ folder = {}
  /\ published = [d \in Devices |-> 0]
  /\ written = [d \in Devices |-> 0]
  /\ vv = [r \in Devices |-> NoVector]
  /\ extra = [r \in Devices |-> [d \in Devices |-> {}]]
  /\ taken = [r \in Devices |-> {}]
  /\ known = [r \in Devices |-> {}]
  /\ pending = [r \in Devices |-> {}]

Publish(d) ==
  /\ pending[d] = {}
  /\ published[d] < MaxSeq
  /\ LET s == published[d] + 1
         m == Marked(vv[d][d], extra[d][d], s)
     IN /\ published' = [published EXCEPT ![d] = s]
        /\ folder' = folder \cup {LogFile(d, s)}
        /\ known' = [known EXCEPT ![d] = known[d] \cup {LogFile(d, s)}]
        /\ taken' = [taken EXCEPT ![d] = taken[d] \cup {<<d, s>>}]
        /\ vv' = [vv EXCEPT ![d][d] = m.vv]
        /\ extra' = [extra EXCEPT ![d][d] = m.extra]
  /\ UNCHANGED <<written, pending>>

IngestLog(d, f) ==
  LET m == Marked(vv[d][f.dev], extra[d][f.dev], f.n)
  IN /\ taken' = [taken EXCEPT ![d] = taken[d] \cup {<<f.dev, f.n>>}]
     /\ vv' = [vv EXCEPT ![d][f.dev] = m.vv]
     /\ extra' = [extra EXCEPT ![d][f.dev] = m.extra]

IngestSnapshot(d, f) ==
  /\ taken' = [taken EXCEPT ![d] = taken[d] \cup f.has]
  /\ vv' = [vv EXCEPT ![d] = [e \in Devices |-> Raised(vv[d][e], extra[d][e], f.vv[e]).vv]]
  /\ extra' = [extra EXCEPT ![d] = [e \in Devices |-> Raised(vv[d][e], extra[d][e], f.vv[e]).extra]]

Read(d) ==
  /\ pending[d] = {}
  /\ \E f \in folder \ known[d] :
       /\ known' = [known EXCEPT ![d] = (known[d] \cup {f}) \cap folder]
       /\ IF f.kind = "log" THEN IngestLog(d, f) ELSE IngestSnapshot(d, f)
  /\ UNCHANGED <<folder, published, written, pending>>

WriteSnapshot(d) ==
  /\ pending[d] = {}
  /\ written[d] < MaxSnaps
  /\ LET n == written[d] + 1
         snap == SnapFile(d, n, vv[d], taken[d])
     IN /\ folder' = folder \cup {snap}
        /\ known' = [known EXCEPT ![d] = known[d] \cup {snap}]
        /\ written' = [written EXCEPT ![d] = n]
        /\ pending' = [pending EXCEPT ![d] = RetiredBy(known[d], snap, vv[d], TRUE)]
  /\ UNCHANGED <<published, vv, extra, taken>>

PruneIdle(d) ==
  /\ pending[d] = {}
  /\ OwnSnapshots(d) /= {}
  /\ LET own == NewestOwn(d)
     IN pending' = [pending EXCEPT ![d] = RetiredBy(known[d], own, own.vv, IdleRemovesSnapshots)]
  /\ UNCHANGED <<folder, published, written, vv, extra, taken, known>>

RemoveOne(d) ==
  /\ \E f \in pending[d] :
       /\ folder' = folder \ {f}
       /\ pending' = [pending EXCEPT ![d] = pending[d] \ {f}]
  /\ UNCHANGED <<published, written, vv, extra, taken, known>>

GiveUp(d) ==
  /\ pending[d] /= {}
  /\ pending' = [pending EXCEPT ![d] = {}]
  /\ UNCHANGED <<folder, published, written, vv, extra, taken, known>>

Next == \E d \in Devices :
  \/ Publish(d)
  \/ Read(d)
  \/ WriteSnapshot(d)
  \/ PruneIdle(d)
  \/ RemoveOne(d)
  \/ GiveUp(d)

Spec == Init /\ [][Next]_vars

Symmetry == Permutations(Devices)

Published == UNION {{<<d, s>> : s \in 1 .. published[d]} : d \in Devices}

TypeOK ==
  /\ folder \subseteq Files
  /\ published \in [Devices -> 0 .. MaxSeq]
  /\ written \in [Devices -> 0 .. MaxSnaps]
  /\ vv \in [Devices -> Vectors]
  /\ extra \in [Devices -> [Devices -> SUBSET Seqs]]
  /\ taken \in [Devices -> SUBSET LogIds]
  /\ known \in [Devices -> SUBSET Files]
  /\ pending \in [Devices -> SUBSET Files]
  /\ \A r, d \in Devices : \A s \in extra[r][d] : s > vv[r][d]

Recoverable ==
  \A l \in Published :
    \/ LogFile(l[1], l[2]) \in folder
    \/ \E f \in folder : f.kind = "snap" /\ l \in f.has

VectorsHonest ==
  /\ \A r, d \in Devices :
       /\ \A s \in 1 .. vv[r][d] : <<d, s>> \in taken[r]
       /\ \A s \in extra[r][d] : <<d, s>> \in taken[r]
  /\ \A f \in folder :
       f.kind = "snap" => \A d \in Devices : \A s \in 1 .. f.vv[d] : <<d, s>> \in f.has

====
