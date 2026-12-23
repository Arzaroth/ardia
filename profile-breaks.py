import subprocess, sys
D="crates/ardia-app/src/idle_profiles/deletion.rs"; N="crates/ardia-state/src/store/noted_deletion.rs"; S="crates/ardia-state/src/store.rs"
breaks=[
 ("the notes are not applied",S,"if let Some(beside) = files.deletions_beside() {","if let Some(beside) = files.deletions_beside().filter(|_| false) {"),
 ("a finished deletion is ticked off",N,"!matches!(*self.shared.session_left_alone.lock(), LeftAlone::No)","!matches!(*self.shared.session_left_alone.lock(), LeftAlone::No | LeftAlone::Unread | LeftAlone::Read(_))"),
 ("data that another profile uses goes at once",D,"let others = in_session.into_iter().flatten();","let others = in_session.into_iter().flatten().take(0);"),
 ("a session not read yet counts as read",D,"folder.said_to_stay = !note.whole_folder || !session_read;","folder.said_to_stay = !note.whole_folder;"),
]
def swap(p,a,b):
    t=open(p,encoding="utf-8").read(); assert t.count(a)==1,(p,a,t.count(a)); return t,t.replace(a,b)
for name,p,a,b in breaks: swap(p,a,b)
if "--check" in sys.argv: print("profile breaks",len(breaks),"match"); sys.exit()
missed=0
for name,p,a,b in breaks:
    old,new=swap(p,a,b); open(p,"w",encoding="utf-8",newline="").write(new)
    r=subprocess.run(["cargo","test","-p","ardia-app","--lib","--","idle_profiles::deletion"],stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,encoding="utf-8",errors="replace")
    open(p,"w",encoding="utf-8",newline="").write(old)
    failed=[l.split()[1].split("::")[-1] for l in r.stdout.splitlines() if l.startswith("test ") and l.endswith("FAILED")]
    word="caught by "+", ".join(sorted(failed)) if failed else "MISSED" if "test result" in r.stdout else "DID NOT BUILD"
    if word=="DID NOT BUILD": print("\n".join(l[:200] for l in r.stdout.splitlines() if l.startswith("error"))[:900])
    missed+=not failed; print("BREAK profiles |",name,"|",word,flush=True)
sys.exit(missed)
