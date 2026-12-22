use std::cell::RefCell;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSResponder, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use super::*;

pub mod code;
mod row;
use row::RowView;

fn class(name: &std::ffi::CStr) -> Option<&'static AnyClass> {
    AnyClass::get(name)
}

fn color(name: &str) -> Option<Retained<AnyObject>> {
    let colors = class(c"NSColor")?;
    let selector = objc2::runtime::Sel::register(&std::ffi::CString::new(name).ok()?);
    unsafe { msg_send![colors, performSelector: selector] }
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiAutofillList"]
    pub struct ListView;

    impl ListView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiAutofillWash"]
    pub struct WashView;

    impl WashView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds: NSRect = unsafe { msg_send![self, bounds] };
            fill(bounds, "textBackgroundColor", 0.4);
        }
    }
);

const GLASS_RADIUS: f64 = 16.0;

fn fill(bounds: NSRect, name: &str, alpha: f64) {
    let (Some(color), Some(paths)) = (color(name), class(c"NSBezierPath")) else {
        return;
    };
    unsafe {
        let color: Retained<AnyObject> = msg_send![&*color, colorWithAlphaComponent: alpha];
        let _: () = msg_send![&*color, setFill];
        let _: () = msg_send![paths, fillRect: bounds];
    }
}

fn round_corners(view: &AnyObject, radius: f64) {
    unsafe {
        let _: () = msg_send![view, setWantsLayer: Bool::YES];
        let layer: Option<Retained<AnyObject>> = msg_send![view, layer];
        if let Some(layer) = layer {
            let _: () = msg_send![&*layer, setCornerRadius: radius];
            let _: () = msg_send![&*layer, setCornerCurve: &*NSString::from_str("continuous")];
            let _: () = msg_send![&*layer, setMasksToBounds: Bool::YES];
        }
    }
}

struct Shown {
    look: Look,
    panel: Retained<AnyObject>,
    scroll: Retained<AnyObject>,
    list: Retained<ListView>,
    views: Vec<Retained<RowView>>,
    rows: Vec<Row>,
    selected: Option<usize>,
    parent: Option<Retained<AnyObject>>,
    observers: Vec<Retained<AnyObject>>,
    on_pick: Option<std::rc::Rc<dyn Fn(Row)>>,
    on_select: Option<std::rc::Rc<dyn Fn()>>,
    on_dismiss: Option<std::rc::Rc<dyn Fn()>>,
    visible: bool,
}

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

fn hovered(index: usize) {
    select(Some(index), true);
}

fn clicked(index: usize) {
    let pick = SHOWN.with(|s| {
        let shown = s.borrow();
        let shown = shown.as_ref()?;
        let row = shown.rows.get(index)?.clone();
        Some((row, shown.on_pick.clone()?))
    });
    if let Some((row, pick)) = pick {
        pick(row);
    }
}

fn select(index: Option<usize>, notify: bool) {
    let callback = SHOWN.with(|s| {
        let mut slot = s.borrow_mut();
        let shown = slot.as_mut()?;
        shown.selected = index.filter(|i| shown.rows.get(*i).is_some_and(|r| r.enabled));
        for (i, view) in shown.views.iter().enumerate() {
            view.set_highlighted(Some(i) == shown.selected);
        }
        if let Some(selected) = shown.selected
            && let Some(view) = shown.views.get(selected)
        {
            unsafe {
                let bounds: NSRect = msg_send![&**view, bounds];
                let _: Bool = msg_send![&**view, scrollRectToVisible: bounds];
            }
        }
        notify.then(|| shown.on_select.clone()).flatten()
    });
    if let Some(callback) = callback {
        callback();
    }
}

fn dress(
    mtm: MainThreadMarker,
    panel: &AnyObject,
    look: Look,
    glass: Option<Retained<NSView>>,
) -> Option<Retained<AnyObject>> {
    let effects = class(c"NSVisualEffectView")?;
    unsafe {
        let _: () = msg_send![panel, setReleasedWhenClosed: Bool::NO];
        let _: () = msg_send![panel, setHasShadow: Bool::YES];
        let _: () = msg_send![panel, setOpaque: Bool::NO];
        if let Some(clear) = color("clearColor") {
            let _: () = msg_send![panel, setBackgroundColor: &*clear];
        }
        let _: () = msg_send![panel, setAnimationBehavior: 2isize];
        let (material, radius) = match look {
            Look::Menu => (5isize, 8.0f64),
            Look::Glass => (6isize, GLASS_RADIUS),
        };
        let on_glass = glass.is_some();
        let effect: Retained<AnyObject> = match glass {
            Some(glass) => {
                let effect: Retained<AnyObject> = Retained::cast_unchecked(glass);
                let _: () = msg_send![&*effect, setCornerRadius: radius];
                effect
            }
            None => {
                let effect: Retained<AnyObject> = msg_send![effects, new];
                let _: () = msg_send![&*effect, setMaterial: material];
                let _: () = msg_send![&*effect, setBlendingMode: 0isize];
                let _: () = msg_send![&*effect, setState: 1isize];
                let _: () = msg_send![&*effect, setWantsLayer: Bool::YES];
                let layer: Option<Retained<AnyObject>> = msg_send![&*effect, layer];
                if let Some(layer) = layer {
                    let _: () = msg_send![&*layer, setCornerRadius: radius];
                    let _: () = msg_send![&*layer, setMasksToBounds: Bool::YES];
                }
                if look == Look::Glass {
                    round_corners(&effect, radius);
                }
                effect
            }
        };
        let host = if on_glass {
            let wash: Retained<WashView> =
                msg_send![WashView::alloc(mtm), initWithFrame: NSRect::ZERO];
            let _: () = msg_send![&*wash, setAutoresizingMask: 18usize];
            round_corners(&wash, GLASS_RADIUS);
            let _: () = msg_send![&*effect, setContentView: &*wash];
            Retained::cast_unchecked(wash)
        } else {
            effect.clone()
        };
        let _: () = msg_send![panel, setContentView: &*effect];
        Some(host)
    }
}

fn make_panel(
    mtm: MainThreadMarker,
    look: Look,
    glass: Option<Retained<NSView>>,
) -> Option<(Retained<AnyObject>, Retained<AnyObject>, Retained<ListView>)> {
    let panels = class(c"NSPanel")?;
    let scrolls = class(c"NSScrollView")?;
    unsafe {
        let style: usize = 1 << 7;
        let allocated: objc2::rc::Allocated<AnyObject> = msg_send![panels, alloc];
        let panel: Option<Retained<AnyObject>> = msg_send![
            allocated,
            initWithContentRect: NSRect::ZERO,
            styleMask: style,
            backing: 2usize,
            defer: Bool::YES
        ];
        let panel = panel?;
        let _: () = msg_send![&*panel, setHidesOnDeactivate: Bool::YES];
        let _: () = msg_send![&*panel, setBecomesKeyOnlyIfNeeded: Bool::YES];
        let _: () = msg_send![&*panel, setAccessibilityRole: &*NSString::from_str("AXMenu")];
        let scroll: Retained<AnyObject> = msg_send![scrolls, new];
        let _: () = msg_send![&*scroll, setDrawsBackground: Bool::NO];
        let _: () = msg_send![&*scroll, setHasVerticalScroller: Bool::YES];
        let _: () = msg_send![&*scroll, setAutohidesScrollers: Bool::YES];
        let _: () = msg_send![&*scroll, setBorderType: 0usize];
        let list: Retained<ListView> = msg_send![ListView::alloc(mtm), initWithFrame: NSRect::ZERO];
        let _: () = msg_send![&*scroll, setDocumentView: &*list];
        let host = dress(mtm, &panel, look, glass)?;
        let _: () = msg_send![&*host, addSubview: &*scroll];
        Some((panel, scroll, list))
    }
}

fn screen_frame(field: NSRect, window: &AnyObject) -> Frame {
    unsafe {
        let anchor = NSPoint::new(
            field.origin.x + field.size.width / 2.0,
            field.origin.y + field.size.height / 2.0,
        );
        let mut chosen: Option<Retained<AnyObject>> = None;
        if let Some(screens) = class(c"NSScreen") {
            let all: Retained<AnyObject> = msg_send![screens, screens];
            let count: usize = msg_send![&*all, count];
            for index in 0..count {
                let screen: Retained<AnyObject> = msg_send![&*all, objectAtIndex: index];
                let frame: NSRect = msg_send![&*screen, frame];
                if anchor.x >= frame.origin.x
                    && anchor.y >= frame.origin.y
                    && anchor.x < frame.origin.x + frame.size.width
                    && anchor.y < frame.origin.y + frame.size.height
                {
                    chosen = Some(screen);
                    break;
                }
            }
        }
        let chosen = chosen.or_else(|| msg_send![window, screen]);
        match chosen {
            Some(screen) => {
                let visible: NSRect = msg_send![&*screen, visibleFrame];
                Frame {
                    x: visible.origin.x,
                    y: visible.origin.y,
                    width: visible.size.width,
                    height: visible.size.height,
                }
            }
            None => Frame {
                x: -100_000.0,
                y: -100_000.0,
                width: 200_000.0,
                height: 200_000.0,
            },
        }
    }
}

pub struct Handlers {
    pub on_pick: std::rc::Rc<dyn Fn(Row)>,
    pub on_select: std::rc::Rc<dyn Fn()>,
    pub on_dismiss: std::rc::Rc<dyn Fn()>,
    pub glass: fn() -> Option<Retained<NSView>>,
}

pub fn show(
    look: Look,
    rows: Vec<Row>,
    first_chosen: bool,
    field_in_view: NSRect,
    view: &AnyObject,
    handlers: Handlers,
) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let window: Option<Retained<AnyObject>> = unsafe { msg_send![view, window] };
    let Some(window) = window else {
        return false;
    };
    let field = unsafe {
        let in_window: NSRect =
            msg_send![view, convertRect: field_in_view, toView: std::ptr::null::<AnyObject>()];
        let on_screen: NSRect = msg_send![&*window, convertRectToScreen: in_window];
        on_screen
    };
    let screen = screen_frame(field, &window);
    let placed = panel_frame(
        look,
        &rows,
        Frame {
            x: field.origin.x,
            y: field.origin.y,
            width: field.size.width,
            height: field.size.height,
        },
        screen,
    );
    let kept = selected_row();
    if SHOWN.with(|s| s.borrow().as_ref().is_some_and(|shown| shown.look != look)) {
        dismissed();
        close();
        SHOWN.with(|s| s.borrow_mut().take());
    }
    let made = SHOWN.with(|s| s.borrow().is_none());
    if made {
        let Some((panel, scroll, list)) = make_panel(mtm, look, (handlers.glass)()) else {
            return false;
        };
        SHOWN.with(|s| {
            *s.borrow_mut() = Some(Shown {
                look,
                panel,
                scroll,
                list,
                views: Vec::new(),
                rows: Vec::new(),
                selected: None,
                parent: None,
                observers: Vec::new(),
                on_pick: None,
                on_select: None,
                on_dismiss: None,
                visible: false,
            })
        });
    }
    let content = look.content_height(&rows);
    let inset = look.metrics().inset;
    let watch_parent = SHOWN.with(|s| {
        let mut slot = s.borrow_mut();
        let Some(shown) = slot.as_mut() else {
            return false;
        };
        shown.on_pick = Some(handlers.on_pick.clone());
        shown.on_select = Some(handlers.on_select.clone());
        shown.on_dismiss = Some(handlers.on_dismiss.clone());
        unsafe {
            let frame = NSRect::new(
                NSPoint::new(placed.x, placed.y),
                NSSize::new(placed.width, placed.height),
            );
            let _: () = msg_send![&*shown.panel, setFrame: frame, display: Bool::NO];
            let _: () = msg_send![&*shown.scroll, setFrame: NSRect::new(NSPoint::new(0.0, inset), NSSize::new(placed.width, placed.height - inset * 2.0))];
            for view in shown.views.drain(..) {
                let _: () = msg_send![&*view, removeFromSuperview];
            }
            let _: () = msg_send![&*shown.list, setFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(placed.width, content))];
            let mut y = 0.0;
            for (index, row) in rows.iter().enumerate() {
                let view = RowView::make(mtm, index, row, look);
                let height = look.row_height(row);
                let _: () = msg_send![&*view, setFrame: NSRect::new(NSPoint::new(inset, y), NSSize::new(placed.width - inset * 2.0, height))];
                y += height + look.metrics().between;
                let _: () = msg_send![&*shown.list, addSubview: &*view];
                shown.views.push(view);
            }
            let clip: Retained<AnyObject> = msg_send![&*shown.scroll, contentView];
            let _: () = msg_send![&*clip, scrollToPoint: NSPoint::new(0.0, 0.0)];
            let _: () = msg_send![&*shown.scroll, reflectScrolledClipView: &*clip];
        }
        shown.rows = rows.clone();
        let same_parent = shown
            .parent
            .as_ref()
            .is_some_and(|p| std::ptr::eq(&**p, &*window));
        unsafe {
            let current: Option<Retained<AnyObject>> = msg_send![&*shown.panel, parentWindow];
            if !current.as_ref().is_some_and(|c| std::ptr::eq(&**c, &*window)) {
                if let Some(current) = current {
                    let _: () = msg_send![&*current, removeChildWindow: &*shown.panel];
                }
                let _: () = msg_send![&*window, addChildWindow: &*shown.panel, ordered: 1isize];
            }
            let _: () = msg_send![&*shown.panel, orderFront: std::ptr::null::<AnyObject>()];
            let _: () = msg_send![&*shown.panel, invalidateShadow];
        }
        shown.visible = true;
        !same_parent
    });
    let index = kept
        .and_then(|k| rows.iter().position(|r| *r == k))
        .or_else(|| {
            first_chosen
                .then(|| next_selection(&rows, None, 1))
                .flatten()
        });
    select(index, false);
    if watch_parent {
        watch(&window);
    }
    true
}

fn watch(window: &AnyObject) {
    unwatch();
    let Some(centers) = class(c"NSNotificationCenter") else {
        return;
    };
    let names = [
        "NSWindowDidResignKeyNotification",
        "NSWindowWillCloseNotification",
        "NSWindowDidResizeNotification",
        "NSWindowWillEnterFullScreenNotification",
    ];
    let observers: Vec<Retained<AnyObject>> = unsafe {
        let center: Retained<AnyObject> = msg_send![centers, defaultCenter];
        let queues = class(c"NSOperationQueue");
        let main: Option<Retained<AnyObject>> = match queues {
            Some(queues) => msg_send![queues, mainQueue],
            None => None,
        };
        names
            .iter()
            .filter_map(|name| {
                let block = RcBlock::new(|_note: *mut AnyObject| dismissed());
                msg_send![
                    &*center,
                    addObserverForName: &*NSString::from_str(name),
                    object: window,
                    queue: main.as_deref().map_or(std::ptr::null(), |q| q as *const AnyObject),
                    usingBlock: &*block
                ]
            })
            .collect()
    };
    SHOWN.with(|s| {
        if let Some(shown) = s.borrow_mut().as_mut() {
            shown.parent =
                unsafe { Retained::retain(window as *const AnyObject as *mut AnyObject) };
            shown.observers = observers;
        }
    });
}

fn unwatch() {
    let observers = SHOWN.with(|s| {
        s.borrow_mut()
            .as_mut()
            .map(|shown| {
                shown.parent = None;
                std::mem::take(&mut shown.observers)
            })
            .unwrap_or_default()
    });
    let Some(centers) = class(c"NSNotificationCenter") else {
        return;
    };
    unsafe {
        let center: Retained<AnyObject> = msg_send![centers, defaultCenter];
        for observer in observers {
            let _: () = msg_send![&*center, removeObserver: &*observer];
        }
    }
}

fn dismissed() {
    if !is_shown() {
        return;
    }
    let dismiss = SHOWN.with(|s| {
        s.borrow()
            .as_ref()
            .and_then(|shown| shown.on_dismiss.clone())
    });
    close();
    if let Some(dismiss) = dismiss {
        dismiss();
    }
}

pub fn is_shown() -> bool {
    SHOWN.with(|s| {
        s.borrow().as_ref().is_some_and(|shown| {
            shown.visible && {
                let visible: Bool = unsafe { msg_send![&*shown.panel, isVisible] };
                visible.as_bool()
            }
        })
    })
}

pub fn selected_row() -> Option<Row> {
    SHOWN.with(|s| {
        let shown = s.borrow();
        let shown = shown.as_ref()?;
        shown.selected.and_then(|i| shown.rows.get(i).cloned())
    })
}

pub fn move_selection(step: i32) {
    let next = SHOWN.with(|s| {
        let shown = s.borrow();
        let shown = shown.as_ref()?;
        next_selection(&shown.rows, shown.selected, step)
    });
    if next.is_some() {
        select(next, true);
    }
}

pub fn close() {
    SHOWN.with(|s| {
        if let Some(shown) = s.borrow_mut().as_mut() {
            shown.selected = None;
            shown.visible = false;
        }
    });
    unwatch();
    SHOWN.with(|s| {
        if let Some(shown) = s.borrow().as_ref() {
            unsafe {
                let parent: Option<Retained<AnyObject>> = msg_send![&*shown.panel, parentWindow];
                if let Some(parent) = parent {
                    let _: () = msg_send![&*parent, removeChildWindow: &*shown.panel];
                }
                let _: () = msg_send![&*shown.panel, orderOut: std::ptr::null::<AnyObject>()];
            }
        }
    });
}

#[cfg(test)]
#[test]
fn native_classes_match_their_protocols() {
    use objc2::ClassType as _;
    crate::platform::native_audit::assert_conforms(RowView::class(), &[]);
    crate::platform::native_audit::assert_conforms(ListView::class(), &[]);
    crate::platform::native_audit::assert_conforms(WashView::class(), &[]);
}
