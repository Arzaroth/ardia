use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, NSObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSEvent, NSResponder, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use super::row::{glass_font, passwords_icon};
use super::{
    CODE_DIGITS, CODE_SIZE, CodeEntry, Frame, Look, class, code_frame, color, dress, fill,
    round_corners, screen_frame,
};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
}

const ANY_SESSION: i32 = 0;
const LEFT_MOUSE_DOWN: u32 = 1;
const CLICKS: usize = (1 << 1) | (1 << 3);
const COMMAND: usize = 1 << 20;
const MARGIN: f64 = 12.0;
const BOX: (f64, f64) = (37.0, 48.0);

pub type Answered = Rc<dyn Fn(Option<String>)>;

struct Asked {
    panel: Retained<AnyObject>,
    view: Retained<CodeView>,
    parent: Retained<AnyObject>,
    monitor: Option<Retained<AnyObject>>,
    observers: Vec<Retained<AnyObject>>,
    shown_at: Instant,
    answered: Option<Answered>,
}

thread_local! {
    static ASKED: RefCell<Option<Asked>> = const { RefCell::new(None) };
}

#[derive(Default)]
pub struct BoxIvars {
    digit: RefCell<String>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiCodeBox"]
    #[ivars = BoxIvars]
    pub struct BoxView;

    impl BoxView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds: NSRect = unsafe { msg_send![self, bounds] };
            fill(bounds, "textColor", 0.08);
            let digit = self.ivars().digit.borrow().clone();
            let Some(style) = attributes(22.0, 0.23, "textColor") else {
                return;
            };
            let digit = NSString::from_str(&digit);
            unsafe {
                let size: NSSize = msg_send![&*digit, sizeWithAttributes: &*style];
                let at = NSPoint::new(
                    (bounds.size.width - size.width) / 2.0,
                    (bounds.size.height - size.height) / 2.0,
                );
                let _: () = msg_send![&*digit, drawAtPoint: at, withAttributes: &*style];
            }
        }
    }
);

pub struct CodeIvars {
    entry: RefCell<CodeEntry>,
    boxes: RefCell<Vec<Retained<BoxView>>>,
    title: Retained<AnyObject>,
    message: Retained<AnyObject>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiCodeEntry"]
    #[ivars = CodeIvars]
    pub struct CodeView;

    impl CodeView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            hold_focus();
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            match typed(event).as_str() {
                "\u{1b}" => close(),
                "\u{7f}" | "\u{8}" => self.erase(),
                text => self.take(text),
            }
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            self.shortcut(event)
        }
    }
);

fn typed(event: &NSEvent) -> String {
    let text: Option<Retained<NSString>> = unsafe { msg_send![event, characters] };
    text.map(|text| text.to_string()).unwrap_or_default()
}

fn pasted() -> String {
    let Some(boards) = class(c"NSPasteboard") else {
        return String::new();
    };
    let text: Option<Retained<NSString>> = unsafe {
        let board: Retained<AnyObject> = msg_send![boards, generalPasteboard];
        msg_send![&*board, stringForType: &*NSString::from_str("public.utf8-plain-text")]
    };
    text.map(|text| text.to_string()).unwrap_or_default()
}

fn attributes(size: f64, weight: f64, ink: &str) -> Option<Retained<AnyObject>> {
    let (font, color) = (glass_font(size, weight)?, color(ink)?);
    let dictionary = class(c"NSMutableDictionary")?;
    unsafe {
        let style: Retained<AnyObject> = msg_send![dictionary, new];
        let _: () = msg_send![&*style, setObject: &*font, forKey: &*NSString::from_str("NSFont")];
        let _: () = msg_send![&*style, setObject: &*color, forKey: &*NSString::from_str("NSColor")];
        Some(style)
    }
}

fn label(text: &str, size: f64, weight: f64, strength: f64) -> Option<Retained<AnyObject>> {
    let fields = class(c"NSTextField")?;
    unsafe {
        let field: Retained<AnyObject> =
            msg_send![fields, labelWithString: &*NSString::from_str(text)];
        if let (Some(font), Some(ink)) = (glass_font(size, weight), color("textColor")) {
            let _: () = msg_send![&*field, setFont: &*font];
            let _: () = msg_send![&*field, setTextColor: &*ink];
        }
        let _: () = msg_send![&*field, setAlphaValue: strength];
        Some(field)
    }
}

impl CodeView {
    fn make(mtm: MainThreadMarker) -> Option<Retained<Self>> {
        let this = Self::alloc(mtm).set_ivars(CodeIvars {
            entry: RefCell::default(),
            boxes: RefCell::default(),
            title: label("Connect Apple Passwords", 13.0, 0.23, 1.0)?,
            message: label("", 11.0, 0.0, 0.65)?,
        });
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(CODE_SIZE.0, CODE_SIZE.1));
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        let place = |part: &AnyObject, x: f64, y: f64, width: f64, height: f64| unsafe {
            let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
            let _: () = msg_send![part, setFrame: frame];
            let _: () = msg_send![&*view, addSubview: part];
        };
        if let Some(icon) = passwords_icon() {
            place(&icon, MARGIN, MARGIN, 32.0, 32.0);
        }
        let text = CODE_SIZE.0 - 50.0 - MARGIN;
        place(&view.ivars().title, 50.0, 13.0, text, 16.0);
        place(&view.ivars().message, 50.0, 29.5, text, 14.0);
        let gap =
            (CODE_SIZE.0 - MARGIN * 2.0 - BOX.0 * CODE_DIGITS as f64) / (CODE_DIGITS - 1) as f64;
        for index in 0..CODE_DIGITS {
            let made = BoxView::alloc(mtm).set_ivars(BoxIvars::default());
            let made: Retained<BoxView> =
                unsafe { msg_send![super(made), initWithFrame: NSRect::ZERO] };
            round_corners(&made, 9.0);
            let x = MARGIN + (BOX.0 + gap) * index as f64;
            place(&made, x, CODE_SIZE.1 - MARGIN - BOX.1, BOX.0, BOX.1);
            view.ivars().boxes.borrow_mut().push(made);
        }
        unsafe {
            let _: () = msg_send![&*view, setAccessibilityElement: Bool::YES];
            let _: () =
                msg_send![&*view, setAccessibilityRole: &*NSString::from_str("AXTextField")];
            let _: () =
                msg_send![&*view, setAccessibilityLabel: &*NSString::from_str("Six-digit code")];
        }
        Some(view)
    }

    fn ask(&self, message: &str) {
        *self.ivars().entry.borrow_mut() = CodeEntry::default();
        unsafe {
            let message = NSString::from_str(message);
            let _: () = msg_send![&*self.ivars().message, setStringValue: &*message];
            let _: () = msg_send![self, setAccessibilityHelp: &*message];
        }
        self.refresh();
    }

    fn shortcut(&self, event: &NSEvent) -> bool {
        let flags: usize = unsafe { msg_send![event, modifierFlags] };
        if flags & COMMAND == 0 {
            return false;
        }
        let key = typed(event);
        if key == "v" {
            self.take(&pasted());
            return true;
        }
        close();
        key == "."
    }

    fn erase(&self) {
        if waiting() {
            self.ivars().entry.borrow_mut().erase();
            self.refresh();
        }
    }

    fn take(&self, text: &str) {
        if !waiting() {
            return;
        }
        let full = self.ivars().entry.borrow_mut().insert(text);
        self.refresh();
        if full {
            let code = self.ivars().entry.borrow().digits().to_owned();
            answer(Some(code));
        }
    }

    fn refresh(&self) {
        let digits = self.ivars().entry.borrow().digits().to_owned();
        let ink = color("controlAccentColor").and_then(|accent| -> Option<Retained<AnyObject>> {
            unsafe { msg_send![&*accent, performSelector: sel!(CGColor)] }
        });
        for (index, shown) in self.ivars().boxes.borrow().iter().enumerate() {
            let digit = digits.get(index..index + 1).unwrap_or_default();
            digit.clone_into(&mut shown.ivars().digit.borrow_mut());
            unsafe {
                let layer: Option<Retained<AnyObject>> = msg_send![&**shown, layer];
                if let (Some(layer), Some(ink)) = (layer, &ink) {
                    let width = if index == digits.len() { 2.0 } else { 0.0 };
                    let _: () = msg_send![&*layer, setBorderWidth: width];
                    let _: () = msg_send![&*layer, setValue: &**ink, forKey: &*NSString::from_str("borderColor")];
                }
                let _: () = msg_send![&**shown, setNeedsDisplay: Bool::YES];
            }
        }
        unsafe {
            let _: () = msg_send![self, setAccessibilityValue: &*NSString::from_str(&digits)];
        }
    }
}

extern "C" fn yes(_: &AnyObject, _: Sel) -> Bool {
    Bool::YES
}

fn key_panel() -> Option<Retained<AnyObject>> {
    const NAME: &std::ffi::CStr = c"ArdiaGpuiCodePanel";
    let panels = AnyClass::get(NAME).or_else(|| {
        let mut made = ClassBuilder::new(NAME, class(c"NSPanel")?)?;
        unsafe {
            made.add_method(sel!(canBecomeKeyWindow), yes as extern "C" fn(_, _) -> _);
        }
        Some(made.register())
    })?;
    let borderless_and_nonactivating: usize = 1 << 7;
    unsafe {
        let allocated: objc2::rc::Allocated<AnyObject> = msg_send![panels, alloc];
        msg_send![
            allocated,
            initWithContentRect: NSRect::ZERO,
            styleMask: borderless_and_nonactivating,
            backing: 2usize,
            defer: Bool::YES
        ]
    }
}

fn waiting() -> bool {
    ASKED.with(|asked| {
        asked
            .borrow()
            .as_ref()
            .is_some_and(|asked| asked.answered.is_some())
    })
}

fn answer(code: Option<String>) {
    let answered = ASKED.with(|asked| {
        asked
            .borrow_mut()
            .as_mut()
            .and_then(|asked| asked.answered.take())
    });
    if let Some(answered) = answered {
        answered(code);
    }
}

pub fn close() {
    let Some(asked) = ASKED.with(|asked| asked.borrow_mut().take()) else {
        return;
    };
    unsafe {
        if let (Some(monitor), Some(events)) = (&asked.monitor, class(c"NSEvent")) {
            let _: () = msg_send![events, removeMonitor: &**monitor];
        }
        if let Some(centers) = class(c"NSNotificationCenter") {
            let center: Retained<AnyObject> = msg_send![centers, defaultCenter];
            for observer in &asked.observers {
                let _: () = msg_send![&*center, removeObserver: &**observer];
            }
        }
        let was_key: bool = msg_send![&*asked.panel, isKeyWindow];
        let _: () = msg_send![&*asked.parent, removeChildWindow: &*asked.panel];
        let _: () = msg_send![&*asked.panel, orderOut: std::ptr::null::<AnyObject>()];
        if was_key {
            let _: () = msg_send![&*asked.parent, makeKeyWindow];
        }
    }
    if let Some(answered) = asked.answered {
        answered(None);
    }
}

pub fn hold_focus() {
    let Some((panel, view)) = ASKED.with(|asked| {
        asked
            .borrow()
            .as_ref()
            .map(|asked| (asked.panel.clone(), asked.view.clone()))
    }) else {
        return;
    };
    unsafe {
        let _: () = msg_send![&*panel, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
        let _: Bool = msg_send![&*panel, makeFirstResponder: &*view];
    }
}

pub fn take_focus_back() {
    let Some((panel, shown_at)) = ASKED.with(|asked| {
        asked
            .borrow()
            .as_ref()
            .map(|asked| (asked.panel.clone(), asked.shown_at))
    }) else {
        return;
    };
    let key: bool = unsafe { msg_send![&*panel, isKeyWindow] };
    let clicked = unsafe { CGEventSourceSecondsSinceLastEventType(ANY_SESSION, LEFT_MOUSE_DOWN) };
    if !key && clicked > shown_at.elapsed().as_secs_f64() {
        hold_focus();
    }
}

fn click_monitor(panel: &Retained<AnyObject>) -> Option<Retained<AnyObject>> {
    let events = class(c"NSEvent")?;
    let panel = panel.clone();
    let block = RcBlock::new(move |event: *mut AnyObject| -> *mut AnyObject {
        let inside = unsafe {
            let window: Option<Retained<AnyObject>> = msg_send![event, window];
            window.is_some_and(|window| std::ptr::eq(&*window, &*panel))
        };
        if !inside {
            close();
        }
        event
    });
    unsafe { msg_send![events, addLocalMonitorForEventsMatchingMask: CLICKS, handler: &*block] }
}

fn watch(parent: &AnyObject) -> Vec<Retained<AnyObject>> {
    let Some(centers) = class(c"NSNotificationCenter") else {
        return Vec::new();
    };
    let watched: [(&str, fn()); 2] = [
        ("NSWindowDidBecomeKeyNotification", hold_focus),
        ("NSWindowWillCloseNotification", close),
    ];
    watched
        .iter()
        .filter_map(|(name, react)| {
            let react = *react;
            let block = RcBlock::new(move |_note: *mut AnyObject| react());
            unsafe {
                let center: Retained<AnyObject> = msg_send![centers, defaultCenter];
                msg_send![
                    &*center,
                    addObserverForName: &*NSString::from_str(name),
                    object: parent,
                    queue: std::ptr::null::<AnyObject>(),
                    usingBlock: &*block
                ]
            }
        })
        .collect()
}

pub fn ask(
    message: &str,
    field_in_view: NSRect,
    page: &AnyObject,
    glass: fn() -> Option<Retained<NSView>>,
    answered: Answered,
) -> bool {
    let open = ASKED.with(|asked| {
        let mut asked = asked.borrow_mut();
        let asked = asked.as_mut()?;
        asked.answered = Some(answered.clone());
        asked.shown_at = Instant::now();
        Some(asked.view.clone())
    });
    if let Some(view) = open {
        view.ask(message);
        hold_focus();
        return true;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let parent: Option<Retained<AnyObject>> = unsafe { msg_send![page, window] };
    let (Some(parent), Some(panel), Some(view)) = (parent, key_panel(), CodeView::make(mtm)) else {
        return false;
    };
    let Some(host) = dress(mtm, &panel, Look::Glass, glass()) else {
        return false;
    };
    let field: NSRect = unsafe {
        let in_window: NSRect =
            msg_send![page, convertRect: field_in_view, toView: std::ptr::null::<AnyObject>()];
        msg_send![&*parent, convertRectToScreen: in_window]
    };
    let placed = code_frame(
        Frame {
            x: field.origin.x,
            y: field.origin.y,
            width: field.size.width,
            height: field.size.height,
        },
        screen_frame(field, &parent),
    );
    unsafe {
        let frame = NSRect::new(
            NSPoint::new(placed.x, placed.y),
            NSSize::new(placed.width, placed.height),
        );
        let _: () = msg_send![&*panel, setFrame: frame, display: Bool::NO];
        let _: () = msg_send![&*host, addSubview: &*view];
        let _: () = msg_send![&*parent, addChildWindow: &*panel, ordered: 1isize];
    }
    let asked = Asked {
        monitor: click_monitor(&panel),
        observers: watch(&parent),
        panel,
        view: view.clone(),
        parent,
        shown_at: Instant::now(),
        answered: Some(answered),
    };
    ASKED.with(|slot| *slot.borrow_mut() = Some(asked));
    view.ask(message);
    hold_focus();
    true
}

#[cfg(test)]
#[test]
fn native_classes_match_their_protocols() {
    use objc2::ClassType as _;
    crate::platform::native_audit::assert_conforms(CodeView::class(), &[]);
    crate::platform::native_audit::assert_conforms(BoxView::class(), &[]);
}
