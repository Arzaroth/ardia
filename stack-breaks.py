import subprocess, sys
B="crates/ardia-state/src/"; P=B+"persistence/"; M=P+"mod.rs"; O=P+"session/outlasted.rs"; F=P+"session.rs"; L=P+"leftovers.rs"
RENAME="publish(&temp, &target, |from, to| fs::rename(from, to))?;"
CRASH=["crash_tests"]; LOCK=["crash_tests","locked"]
SETS={
"lock":[
 ("session.json is written in place",M,RENAME,"fs::write(&target, bytes)?;",CRASH),
 ("session.json is removed before the rename",M,RENAME,"let _ = fs::remove_file(&target);\n                "+RENAME,CRASH),
 ("the session is saved before the pin backup",B+"store/save.rs","        let unchanged = revision","        let _ = files.write_session(&state.session_json(), now);\n        let unchanged = revision",CRASH),
 ("the newer session is replaced",P+"session/unchanged.rs","if self.leaves_session_alone()? {","if self.leaves_session_alone()? && json.is_empty() {",LOCK),
 ("another run's recovery file is deleted",F,"files.keep_recovery_aside = files.recovery_present;","files.keep_recovery_aside = false;",LOCK),
 ("another run's recovery file is overwritten",O,"if self.keep_recovery_aside {","if self.keep_recovery_aside && json.is_empty() {",LOCK),
 ("a lock at the save is forgotten",O,"Err(problem) => return Err(problem),","Err(_) => None,",LOCK),
 ("a newer build's session is replaced",O,'Ok(_) | Err("newer")',"Ok(_)",LOCK),
 ("a damaged session counts as whole",O,'matches!(usable_session(&bytes), Ok(_) | Err("newer"))',"usable_session(&bytes).map_or_else(|_| true, |_| true)",LOCK),
 ("the notes beside the session are not applied",B+"store.rs","if let Some(beside) = files.deletions_beside() {","if let Some(beside) = files.deletions_beside().filter(|_| false) {",["only_a_deletion_is_taken"]),
 ("a profile made later is deleted",B+"store/noted_deletion.rs",".filter(|profile| profile.created_at <= beside.written)",".filter(|profile| profile.created_at <= beside.written.max(i64::MAX))",["only_a_deletion_is_taken"]),
],
"leftovers":[
 ("a taken temp name fails the save",M,"                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}\n                opened => return","                opened => return",["a_taken_temp_name"]),
 ("nothing is cleaned up",B+"store.rs","            crate::persistence::leftovers::clean_up_in_background(dir);","            drop(dir);",["leftovers"]),
 ("cut-short leftovers stay",L,".is_err_and(|problem| problem.is_eof())",".is_err_and(|problem| problem.is_eof() && written.len() > 1 << 20)",["leftovers"]),
 ("whole leftovers go",L,"is_ok_and(|bytes| is_cut_short(&bytes))","is_ok_and(|bytes| is_cut_short(&bytes) || !bytes.is_empty())",["leftovers"]),
 ("unreadable leftovers go",L,"fs::read(&path).is_ok_and(|bytes| is_cut_short(&bytes))","fs::read(&path).map_or(true, |bytes| is_cut_short(&bytes))",["leftovers"]),
 ("a live process's leftovers go",L,"is_some_and(|pid| !ardia_platform::process::may_be_running(pid))","is_some()",["leftovers"]),
 ("fresh leftovers go",L,"age.is_some_and(|age| age >= ABANDONED_AFTER)","(age.is_none() || age >= Some(Duration::ZERO))",["leftovers"]),
 ("links are followed (Unix only)",L,"fs::symlink_metadata(path)","fs::metadata(path)",["leftovers"]),
 ("loose names match",L,"(exact && is_saved_document(document))","(exact || is_saved_document(document))",["leftovers"]),
],
"durable":[
 ("Windows doesn't flush the rename",P+"settle_file.rs","super::sync_file(file, to)","{\n        let _ = (file, to);\n        Ok(())\n    }",CRASH),
 ("the folder isn't synced",P+"settle_folder.rs","super::sync_dir(root)","{\n        let _ = root;\n        Ok(())\n    }",CRASH),
]}
def swapped(p,a,b):
    t=open(p,encoding="utf-8",newline="").read()
    if "\r\n" in t: a,b=a.replace("\n","\r\n"),b.replace("\n","\r\n")
    assert t.count(a)==1,(p,a,t.count(a)); return t,t.replace(a,b)
which=sys.argv[1]; missed=0
for name,p,a,b,tests in SETS[which]:
    old,new=swapped(p,a,b)
    if "--check" in sys.argv: continue
    open(p,"w",encoding="utf-8",newline="").write(new)
    r=subprocess.run(["cargo","test","-p","ardia-state","--lib","--",*tests],stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,encoding="utf-8",errors="replace")
    open(p,"w",encoding="utf-8",newline="").write(old)
    failed=[l.split()[1] for l in r.stdout.splitlines() if l.startswith("test ") and l.endswith("FAILED")]
    expected=sys.platform=="win32" and "Unix only" in name
    word="caught by %d: %s"%(len(failed),", ".join(sorted(t.split("::")[-1] for t in failed))) if failed else "not testable here" if expected else "MISSED" if "test result" in r.stdout else "DID NOT BUILD"
    if word=="DID NOT BUILD": print("\n".join(l[:200] for l in r.stdout.splitlines() if l.startswith("error"))[:900])
    missed+=word in("MISSED","DID NOT BUILD"); print("BREAK",which,"|",name,"|",word,flush=True)
if "--check" in sys.argv: print(which,"all",len(SETS[which]),"match")
else: print(which,"missed",missed); sys.exit(missed)
