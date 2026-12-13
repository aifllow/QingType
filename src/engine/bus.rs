use glib::{Object, Value, prelude::*, translate::*};
use std::{
    cell::Cell,
    ffi::{CStr, CString, c_char},
    ptr::{null, null_mut},
};

type Ptr = *mut glib::gobject_ffi::GObject;
#[link(name = "libibus-1.0.so.5", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn ibus_init();
    fn ibus_bus_new() -> Ptr;
    fn ibus_bus_get_connection(bus: Ptr) -> *mut gio::ffi::GDBusConnection;
    fn ibus_bus_request_name(bus: Ptr, name: *const c_char, flags: u32) -> u32;
    fn ibus_factory_new(conn: *mut gio::ffi::GDBusConnection) -> Ptr;
    fn ibus_engine_get_type() -> glib::ffi::GType;
    fn ibus_engine_get_surrounding_text(e: Ptr, s: *mut Ptr, cursor: *mut u32, anchor: *mut u32);
    fn ibus_engine_update_preedit_text_with_mode(
        e: Ptr,
        s: Ptr,
        cursor: u32,
        visible: i32,
        mode: u32,
    );
    fn ibus_engine_update_auxiliary_text(e: Ptr, s: Ptr, visible: i32);
    fn ibus_engine_commit_text(e: Ptr, s: Ptr);
    fn ibus_engine_update_lookup_table(e: Ptr, t: Ptr, visible: i32);
    fn ibus_engine_hide_lookup_table(e: Ptr);
    fn ibus_engine_register_properties(e: Ptr, list: Ptr);
    fn ibus_engine_update_property(e: Ptr, prop: Ptr);
    fn ibus_property_new(
        key: *const c_char,
        kind: u32,
        label: Ptr,
        icon: *const c_char,
        tip: Ptr,
        sensitive: i32,
        visible: i32,
        state: u32,
        children: Ptr,
    ) -> Ptr;
    fn ibus_property_set_symbol(p: Ptr, s: Ptr);
    fn ibus_prop_list_new() -> Ptr;
    fn ibus_prop_list_append(list: Ptr, p: Ptr);
    fn ibus_lookup_table_new(page: u32, cursor: u32, show: i32, wrap: i32) -> Ptr;
    fn ibus_lookup_table_set_orientation(table: Ptr, orientation: i32);
    fn ibus_lookup_table_append_candidate(table: Ptr, text: Ptr);
    fn ibus_lookup_table_append_label(table: Ptr, text: Ptr);
    fn ibus_text_new_from_string(s: *const c_char) -> Ptr;
    fn ibus_text_get_text(t: Ptr) -> *const c_char;
    fn ibus_text_append_attribute(s: Ptr, kind: u32, value: u32, start: u32, end: i32);
}

pub fn run(
    attach: impl Fn(&Object) -> Result<crate::install::session::Idle, String> + 'static,
) -> Result<(), String> {
    let main = glib::MainLoop::new(None, false);
    let quit = main.clone();
    let (bus, conn, factory, engine_type) = unsafe {
        ibus_init();
        let bus: Object = from_glib_full(ibus_bus_new());
        let raw = ibus_bus_get_connection(bus.as_ptr());
        if raw.is_null() {
            return Err("无法连接 IBus".into());
        }
        let conn: gio::DBusConnection = from_glib_none(raw);
        let factory: Object = from_glib_none(ibus_factory_new(raw));
        (bus, conn, factory, from_glib(ibus_engine_get_type()))
    };
    bus.connect_local("disconnected", false, move |_| {
        quit.quit();
        None
    });
    let refresh = crate::install::session::Engine::watch(&main, &conn);
    let serial = Cell::new(0u64);
    factory.connect_local("create-engine", false, move |args| {
        let mut result = Value::from_type(engine_type);
        if args[1].get::<&str>().ok() == Some("qingyan") {
            serial.set(serial.get() + 1);
            let engine = Object::builder_with_type(engine_type)
                .property("engine-name", "qingyan")
                .property("connection", &conn)
                .property(
                    "object-path",
                    format!("/org/freedesktop/IBus/Engine/Qingyan/{}", serial.get()),
                )
                .property("has-focus-id", true)
                .build();
            match attach(&engine) {
                Ok(idle) => unsafe {
                    if let Some(refresh) = &refresh {
                        refresh.attach(&engine, idle);
                    }
                    glib::gobject_ffi::g_value_set_object(
                        result.to_glib_none_mut().0,
                        engine.as_ptr(),
                    )
                },
                Err(e) => eprintln!("{e}"),
            }
        }
        Some(result)
    });
    if unsafe { ibus_bus_request_name(bus.as_ptr(), c"org.freedesktop.IBus.Qingyan".as_ptr(), 0) }
        == 0
    {
        return Err("无法注册轻言引擎".into());
    }
    main.run();
    Ok(())
}

fn text(s: &str) -> Ptr {
    let s = CString::new(s).unwrap_or_default();
    unsafe { ibus_text_new_from_string(s.as_ptr()) }
}
fn property(id: &CStr, label: &str, tip: &str) -> Ptr {
    unsafe {
        ibus_property_new(
            id.as_ptr(),
            0,
            text(label),
            null(),
            text(tip),
            1,
            1,
            0,
            null_mut(),
        )
    }
}
pub struct Panel(pub glib::WeakRef<Object>);
impl Panel {
    fn object(&self) -> Object {
        self.0.upgrade().expect("active engine")
    }

    pub fn request(&self) {
        unsafe {
            ibus_engine_get_surrounding_text(
                self.object().as_ptr(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        }
    }
    pub fn surrounding(v: &Value) -> Option<String> {
        let obj = v.get::<Object>().ok()?;
        let ty = glib::Type::from_name("IBusText")?;
        if !obj.type_().is_a(ty) {
            return None;
        }
        unsafe {
            let p = ibus_text_get_text(obj.as_ptr());
            (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
        }
    }
    pub fn commit(&self, s: &str) {
        if !s.is_empty() {
            unsafe { ibus_engine_commit_text(self.object().as_ptr(), text(s)) }
        }
    }
    pub fn preedit(&self, s: &str, pos: Option<usize>, underline: Option<usize>) {
        let n = s.chars().count();
        unsafe {
            let t = text(s);
            if let Some(i) = underline
                && i < n
            {
                ibus_text_append_attribute(t, 1, 1, i as u32, n as i32)
            }
            ibus_engine_update_preedit_text_with_mode(
                self.object().as_ptr(),
                t,
                pos.unwrap_or(n) as u32,
                (n > 0) as i32,
                0,
            )
        }
    }
    pub fn auxiliary(&self, s: &str) {
        unsafe {
            ibus_engine_update_auxiliary_text(
                self.object().as_ptr(),
                text(s),
                (!s.is_empty()) as i32,
            )
        }
    }
    pub fn hide(&self) {
        unsafe { ibus_engine_hide_lookup_table(self.object().as_ptr()) }
    }
    pub fn lookup(&self, cursor: usize, choices: impl Iterator<Item = String>, labels: &[&str]) {
        unsafe {
            let table = ibus_lookup_table_new(super::PAGE as u32, cursor as u32, 1, 0);
            ibus_lookup_table_set_orientation(table, 0);
            for label in labels {
                ibus_lookup_table_append_label(table, text(label))
            }
            for choice in choices {
                ibus_lookup_table_append_candidate(table, text(&choice))
            }
            ibus_engine_update_lookup_table(self.object().as_ptr(), table, 1)
        }
    }
    pub fn mode(&self, latin: bool, symbol: &str, hint: &str, menu: Option<&str>) {
        let label = if latin {
            "切换到中文"
        } else {
            "切换到英文"
        };
        let item = property(
            c"InputMode",
            label,
            if hint.is_empty() { label } else { hint },
        );
        unsafe {
            ibus_property_set_symbol(item, text(symbol));
            if let Some(name) = menu {
                let list = ibus_prop_list_new();
                ibus_prop_list_append(list, item);
                ibus_prop_list_append(list, property(c"Mode", name, "Ctrl + ;"));
                ibus_prop_list_append(
                    list,
                    property(
                        c"Prefs",
                        concat!("轻言设置 · ", env!("CARGO_PKG_VERSION")),
                        "",
                    ),
                );
                ibus_engine_register_properties(self.object().as_ptr(), list)
            } else {
                ibus_engine_update_property(self.object().as_ptr(), item)
            }
        }
    }
}
