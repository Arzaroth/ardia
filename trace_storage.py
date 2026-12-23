import lldb

MARKS = [('dom_storage_context_wrapper.cc', 384, 'the page storage is asked for'), ('dom_storage_context_wrapper.cc', 376, 'the page storage lost its connection and asked again'), ('storage_service_impl.cc', 124, 'an open store for the same folder is thrown out'), ('storage_service_impl.cc', 128, 'a store is made for a folder'), ('storage_partition_impl.cc', 1455, 'a storage set is made'), ('storage_partition_impl.cc', 220, 'a storage service is started')]
NAMES = {}


def where(frame):
    entry = frame.GetLineEntry()
    name = frame.GetFunctionName()
    place = "%s:%d" % (entry.GetFileSpec().GetFilename(), entry.GetLine()) if entry.IsValid() and entry.GetFileSpec().GetFilename() else ""
    module = frame.GetModule().GetFileSpec().GetFilename() or "?"
    return "%-60s %s" % (place or module, "" if not name or name.startswith("___lldb_unnamed") else name[:110])


def show(frame, location, extra, internal):
    thread = frame.GetThread()
    print("#### %s (thread %s)" % (NAMES[location.GetBreakpoint().GetID()], thread.GetName() or thread.GetIndexID()), flush=True)
    for i in range(min(thread.GetNumFrames(), 45)):
        print("  %2d %s" % (i, where(thread.GetFrameAtIndex(i))), flush=True)
    return False


def loaded(frame, location, extra, internal):
    target = frame.GetThread().GetProcess().GetTarget()
    location.GetBreakpoint().SetEnabled(False)
    print("## engine loaded", flush=True)
    for name, line, meaning in MARKS:
        stop = target.BreakpointCreateByLocation(name, line)
        stop.SetScriptCallbackFunction("trace_storage.show")
        NAMES[stop.GetID()] = meaning
        places = [str(stop.GetLocationAtIndex(i).GetAddress().GetLineEntry().GetLine()) for i in range(stop.GetNumLocations())]
        print("## %s:%d (%s): marked at line %s" % (name, line, meaning, ", ".join(places) or "NOWHERE"), flush=True)
    return False


def opening(frame, location, extra, internal):
    process = frame.GetThread().GetProcess()
    path = process.ReadCStringFromMemory(frame.FindRegister("x0").GetValueAsUnsigned(), 1024, lldb.SBError()) or ""
    if path.endswith("/Chromium Framework"):
        back = process.GetTarget().BreakpointCreateByAddress(frame.GetThread().GetFrameAtIndex(1).GetPC())
        back.SetScriptCallbackFunction("trace_storage.loaded")
        location.GetBreakpoint().SetEnabled(False)
        print("## the app opens the engine", flush=True)
    return False


def __lldb_init_module(debugger, internal):
    watch = debugger.GetSelectedTarget().BreakpointCreateByName("dlopen")
    watch.SetScriptCallbackFunction("trace_storage.opening")
    print("## watching", flush=True)
