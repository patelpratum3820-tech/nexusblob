//! Native Windows UI Automation (raw COM vtable FFI, zero external crates).
//!
//! Replaces slow PowerShell `UIAutomationClient` subprocess cold-starts with
//! direct in-process COM calls to `UIAutomationCore.dll` / `ole32.dll` /
//! `oleaut32.dll`. Every vtable slot index and GUID in this module was verified
//! directly against Windows SDK `10.0.26100.0\um\UIAutomationClient.h`.
//!
//! Safety guardrails:
//! - Initializes COM with `COINIT_MULTITHREADED` on worker threads and calls
//!   `CoUninitialize()` on drop **only** when `CoInitializeEx` returned `S_OK`
//!   or `S_FALSE` (never on `RPC_E_CHANGED_MODE`).
//! - Uses RAII guards (`ComPtr`, `BstrGuard`, `VariantGuard`) so every COM
//!   pointer, `BSTR`, and `VARIANT` is deterministically released.
//! - Caps `GetText` / `ValuePattern` readback length to `MAX_UIA_READBACK_CHARS`
//!   and caps descendant tree scans to `MAX_SCAN_ELEMENTS` to prevent unbounded
//!   allocations or UI stalls on huge documents/windows.

/// Maximum characters returned from `TextPattern.DocumentRange.GetText` or `ValuePattern.CurrentValue`.
pub const MAX_UIA_READBACK_CHARS: usize = 65_536;

/// Maximum descendant elements inspected per `FindAll` call.
#[cfg(windows)]
const MAX_SCAN_ELEMENTS: i32 = 2_000;

/// Maximum parent-walk steps when resolving an ancestor window from `GetFocusedElement`.
#[cfg(windows)]
const MAX_PARENT_WALK: usize = 12;

/// Error returned only when native COM initialization / UIA engine setup fails
/// (distinct from `Ok(None)` which genuinely means "element not found").
#[derive(Debug, Clone)]
pub struct NativeUiaError(pub String);

/// Outcome of a native UIA `InvokePattern` or `TogglePattern` action (zero blind coordinates).
#[derive(Debug, Clone)]
pub struct UiaActionOutcome {
    pub pattern: String,
    pub matched_name: String,
    pub before_state: String,
    pub after_state: String,
    pub state_changed: bool,
}

/// Map a Windows UIA `CONTROLTYPEID` to its programmatic control name.
pub fn control_type_name(id: i32) -> &'static str {
    match id {
        50000 => "Button",
        50003 => "ComboBox",
        50004 => "Edit",
        50005 => "Hyperlink",
        50007 => "ListItem",
        50011 => "MenuItem",
        50019 => "TabItem",
        50020 => "Text",
        50030 => "Document",
        50032 => "Window",
        50033 => "Pane",
        _ => "",
    }
}

/// Interactive control types included in `snapshot_uia_controls_sync`.
pub fn is_snapshot_control_type(name: &str) -> bool {
    matches!(
        name,
        "Edit" | "Button" | "ListItem" | "Hyperlink" | "MenuItem" | "TabItem" | "ComboBox" | "Text"
    )
}

/// Compute `(center_x, center_y, width, height)` from a Win32 RECT (`left, top, right, bottom`).
/// Returns `None` if width or height is non-positive.
pub fn rect_center_size(left: i32, top: i32, right: i32, bottom: i32) -> Option<(i32, i32, i32, i32)> {
    let w = right.saturating_sub(left);
    let h = bottom.saturating_sub(top);
    if w <= 0 || h <= 0 {
        return None;
    }
    let cx = left.saturating_add(w / 2);
    let cy = top.saturating_add(h / 2);
    Some((cx, cy, w, h))
}

/// Truncate a string safely to at most `max_chars` Unicode scalar values.
pub fn clamp_readback_chars(mut s: String, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s;
    }
    if let Some((byte_idx, _)) = s.char_indices().nth(max_chars) {
        s.truncate(byte_idx);
    }
    s
}

/// Case-insensitive name matching helper: returns `Some(true)` for exact match,
/// `Some(false)` for substring match, `None` for no match.
pub fn match_name_score(name: &str, needle_lower: &str) -> Option<bool> {
    let trimmed = name.trim();
    if trimmed.is_empty() || needle_lower.is_empty() {
        return None;
    }
    let low = trimmed.to_lowercase();
    if low == needle_lower {
        Some(true)
    } else if low.contains(needle_lower) {
        Some(false)
    } else {
        None
    }
}

#[cfg(windows)]
mod win {
    use super::{
        clamp_readback_chars, control_type_name, is_snapshot_control_type, match_name_score,
        rect_center_size, NativeUiaError, MAX_PARENT_WALK, MAX_SCAN_ELEMENTS,
        MAX_UIA_READBACK_CHARS,
    };
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    type HResult = i32;
    type Bstr = *mut u16;
    type VariantBool = i16;

    const S_OK: HResult = 0;
    const S_FALSE: HResult = 1;
    const RPC_E_CHANGED_MODE: HResult = 0x8001_0106u32 as i32;
    const COINIT_MULTITHREADED: u32 = 0x0;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;

    const TREE_SCOPE_DESCENDANTS: i32 = 4;

    const UIA_CONTROL_TYPE_PROPERTY_ID: i32 = 30003;
    const UIA_VALUE_PATTERN_ID: i32 = 10002;
    const UIA_INVOKE_PATTERN_ID: i32 = 10000;
    const UIA_TEXT_PATTERN_ID: i32 = 10014;
    const UIA_TOGGLE_PATTERN_ID: i32 = 10015;
    const UIA_EDIT_CONTROL_TYPE_ID: i32 = 50004;
    const UIA_DOCUMENT_CONTROL_TYPE_ID: i32 = 50030;
    const UIA_WINDOW_CONTROL_TYPE_ID: i32 = 50032;
    const UIA_PANE_CONTROL_TYPE_ID: i32 = 50033;

    const VT_I4: u16 = 3;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // Verified against Windows SDK 10.0.26100.0\um\UIAutomationClient.h
    const CLSID_CUI_AUTOMATION: Guid = Guid {
        data1: 0xff48_dba4,
        data2: 0x60ef,
        data3: 0x4201,
        data4: [0xaa, 0x87, 0x54, 0x10, 0x3e, 0xef, 0x59, 0x4e],
    };
    const IID_IUI_AUTOMATION: Guid = Guid {
        data1: 0x30cb_e57d,
        data2: 0xd9d0,
        data3: 0x452a,
        data4: [0xab, 0x13, 0x7a, 0xc5, 0xac, 0x48, 0x25, 0xee],
    };
    const IID_IUI_AUTOMATION_VALUE_PATTERN: Guid = Guid {
        data1: 0xa94c_d8b1,
        data2: 0x0844,
        data3: 0x4cd6,
        data4: [0x9d, 0x2d, 0x64, 0x05, 0x37, 0xab, 0x39, 0xe9],
    };
    const IID_IUI_AUTOMATION_TEXT_PATTERN: Guid = Guid {
        data1: 0x32eb_a289,
        data2: 0x3583,
        data3: 0x42c9,
        data4: [0x9c, 0x59, 0x3b, 0x6d, 0x9a, 0x1e, 0x9b, 0x6a],
    };
    const IID_IUI_AUTOMATION_INVOKE_PATTERN: Guid = Guid {
        data1: 0xfb37_7fbe,
        data2: 0x8ea6,
        data3: 0x46d5,
        data4: [0x9c, 0x73, 0x64, 0x99, 0x64, 0x2d, 0x30, 0x59],
    };
    const IID_IUI_AUTOMATION_TOGGLE_PATTERN: Guid = Guid {
        data1: 0x94cf_8058,
        data2: 0x9b8d,
        data3: 0x4ab9,
        data4: [0x8b, 0xfd, 0x4c, 0xd0, 0xa3, 0x3c, 0x8c, 0x70],
    };

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Variant {
        vt: u16,
        w_reserved1: u16,
        w_reserved2: u16,
        w_reserved3: u16,
        data: [u8; 16], // 24 bytes total on 64-bit Windows
    }

    impl Variant {
        fn empty() -> Self {
            let mut v = Self {
                vt: 0,
                w_reserved1: 0,
                w_reserved2: 0,
                w_reserved3: 0,
                data: [0u8; 16],
            };
            unsafe {
                VariantInit(&mut v);
            }
            v
        }

        fn from_i4(val: i32) -> Self {
            let mut v = Self::empty();
            v.vt = VT_I4;
            v.data[..4].copy_from_slice(&val.to_ne_bytes());
            v
        }
    }

    struct VariantGuard(Variant);

    impl VariantGuard {
        fn new(v: Variant) -> Self {
            Self(v)
        }
    }

    impl Drop for VariantGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = VariantClear(&mut self.0);
            }
        }
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> HResult;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> HResult;
    }

    #[link(name = "oleaut32")]
    extern "system" {
        fn SysFreeString(bstr: Bstr);
        fn SysStringLen(bstr: Bstr) -> u32;
        fn VariantInit(pvarg: *mut Variant);
        fn VariantClear(pvarg: *mut Variant) -> HResult;
    }

    /// Initializes COM with `COINIT_MULTITHREADED`.
    /// Calls `CoUninitialize()` on drop **only** when `CoInitializeEx` returned `S_OK` or `S_FALSE`.
    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn init_mta() -> Result<Self, NativeUiaError> {
            let hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED) };
            match hr {
                S_OK | S_FALSE => Ok(Self { should_uninit: true }),
                RPC_E_CHANGED_MODE => Ok(Self { should_uninit: false }),
                other => Err(NativeUiaError(format!("CoInitializeEx failed: 0x{other:08X}"))),
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct ComPtr(*mut c_void);

    impl ComPtr {
        fn new(ptr: *mut c_void) -> Option<Self> {
            if ptr.is_null() {
                None
            } else {
                Some(Self(ptr))
            }
        }

        fn as_ptr(&self) -> *mut c_void {
            self.0
        }

        unsafe fn vtbl_entry(&self, index: usize) -> *const c_void {
            let vtbl = *(self.0 as *const *const *const c_void);
            *vtbl.add(index)
        }

        fn query_interface(&self, iid: &Guid) -> Option<ComPtr> {
            type Fn = unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HResult;
            let mut out: *mut c_void = null_mut();
            let hr = unsafe {
                let f: Fn = std::mem::transmute(self.vtbl_entry(0));
                f(self.0, iid, &mut out)
            };
            if hr == S_OK {
                ComPtr::new(out)
            } else {
                None
            }
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
            if !self.0.is_null() {
                unsafe {
                    let f: ReleaseFn = std::mem::transmute(self.vtbl_entry(2));
                    let _ = f(self.0);
                }
            }
        }
    }

    struct BstrGuard(Bstr);

    impl BstrGuard {
        fn to_string_clamped(&self, max_chars: usize) -> String {
            if self.0.is_null() {
                return String::new();
            }
            let len = unsafe { SysStringLen(self.0) } as usize;
            let bounded = len.min(max_chars.saturating_mul(2));
            let slice = unsafe { std::slice::from_raw_parts(self.0, bounded) };
            clamp_readback_chars(String::from_utf16_lossy(slice), max_chars)
        }
    }

    impl Drop for BstrGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { SysFreeString(self.0) };
            }
        }
    }

    // --- IUIAutomation helpers (vtable indices verified from UIAutomationClient.h) ---

    fn create_uia() -> Result<ComPtr, NativeUiaError> {
        let mut ptr: *mut c_void = null_mut();
        let hr = unsafe {
            CoCreateInstance(
                &CLSID_CUI_AUTOMATION,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IUI_AUTOMATION,
                &mut ptr,
            )
        };
        if hr != S_OK {
            return Err(NativeUiaError(format!("CoCreateInstance(CUIAutomation) failed: 0x{hr:08X}")));
        }
        ComPtr::new(ptr).ok_or_else(|| NativeUiaError("CUIAutomation returned null".into()))
    }

    fn uia_compare_elements(uia: &ComPtr, el1: &ComPtr, el2: &ComPtr) -> bool {
        // [3] CompareElements(el1, el2, &areSame)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *mut i32) -> HResult;
        let mut same: i32 = 0;
        let hr = unsafe {
            let f: Fn = std::mem::transmute(uia.vtbl_entry(3));
            f(uia.as_ptr(), el1.as_ptr(), el2.as_ptr(), &mut same)
        };
        hr == S_OK && same != 0
    }

    fn uia_get_root(uia: &ComPtr) -> Option<ComPtr> {
        // [5] GetRootElement(&root)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult;
        let mut out: *mut c_void = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(uia.vtbl_entry(5));
            f(uia.as_ptr(), &mut out)
        };
        if hr == S_OK { ComPtr::new(out) } else { None }
    }

    fn uia_element_from_handle(uia: &ComPtr, hwnd: u64) -> Option<ComPtr> {
        if hwnd == 0 {
            return None;
        }
        // [6] ElementFromHandle(hwnd, &element)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HResult;
        let mut out: *mut c_void = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(uia.vtbl_entry(6));
            f(uia.as_ptr(), hwnd as usize as *mut c_void, &mut out)
        };
        if hr == S_OK { ComPtr::new(out) } else { None }
    }

    fn uia_get_focused(uia: &ComPtr) -> Option<ComPtr> {
        // [8] GetFocusedElement(&element)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult;
        let mut out: *mut c_void = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(uia.vtbl_entry(8));
            f(uia.as_ptr(), &mut out)
        };
        if hr == S_OK { ComPtr::new(out) } else { None }
    }

    fn uia_control_view_walker(uia: &ComPtr) -> Option<ComPtr> {
        // [14] get_ControlViewWalker(&walker)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult;
        let mut out: *mut c_void = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(uia.vtbl_entry(14));
            f(uia.as_ptr(), &mut out)
        };
        if hr == S_OK { ComPtr::new(out) } else { None }
    }

    fn uia_raw_view_walker(uia: &ComPtr) -> Option<ComPtr> {
        // [16] get_RawViewWalker(&walker)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult;
        let mut out: *mut c_void = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(uia.vtbl_entry(16));
            f(uia.as_ptr(), &mut out)
        };
        if hr == S_OK { ComPtr::new(out) } else { None }
    }

    fn uia_create_true_condition(uia: &ComPtr) -> Option<ComPtr> {
        // [21] CreateTrueCondition(&cond)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult;
        let mut out: *mut c_void = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(uia.vtbl_entry(21));
            f(uia.as_ptr(), &mut out)
        };
        if hr == S_OK { ComPtr::new(out) } else { None }
    }

    fn uia_create_property_condition_i4(uia: &ComPtr, property_id: i32, value: i32) -> Option<ComPtr> {
        // [23] CreatePropertyCondition(propertyId, VARIANT by value on x64 passed as const* by MSVC ABI, &cond)
        // Windows x64 ABI passes structs > 8 bytes (VARIANT is 24 bytes) by hidden pointer.
        type Fn = unsafe extern "system" fn(*mut c_void, i32, *const Variant, *mut *mut c_void) -> HResult;
        let var = VariantGuard::new(Variant::from_i4(value));
        let mut out: *mut c_void = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(uia.vtbl_entry(23));
            f(uia.as_ptr(), property_id, &var.0, &mut out)
        };
        if hr == S_OK { ComPtr::new(out) } else { None }
    }

    fn uia_create_or_condition(uia: &ComPtr, c1: &ComPtr, c2: &ComPtr) -> Option<ComPtr> {
        // [28] CreateOrCondition(c1, c2, &out)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *mut *mut c_void) -> HResult;
        let mut out: *mut c_void = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(uia.vtbl_entry(28));
            f(uia.as_ptr(), c1.as_ptr(), c2.as_ptr(), &mut out)
        };
        if hr == S_OK { ComPtr::new(out) } else { None }
    }

    // --- IUIAutomationTreeWalker ---

    fn walker_get_parent(walker: &ComPtr, el: &ComPtr) -> Option<ComPtr> {
        // [3] GetParentElement(el, &parent)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HResult;
        let mut out: *mut c_void = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(walker.vtbl_entry(3));
            f(walker.as_ptr(), el.as_ptr(), &mut out)
        };
        if hr == S_OK { ComPtr::new(out) } else { None }
    }

    // --- IUIAutomationElement ---

    fn el_find_all(el: &ComPtr, scope: i32, cond: &ComPtr) -> Option<ComPtr> {
        // [6] FindAll(scope, condition, &found)
        type Fn = unsafe extern "system" fn(*mut c_void, i32, *mut c_void, *mut *mut c_void) -> HResult;
        let mut out: *mut c_void = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(el.vtbl_entry(6));
            f(el.as_ptr(), scope, cond.as_ptr(), &mut out)
        };
        if hr == S_OK { ComPtr::new(out) } else { None }
    }

    fn el_get_current_pattern(el: &ComPtr, pattern_id: i32) -> Option<ComPtr> {
        // [16] GetCurrentPattern(patternId, &patternObject)
        type Fn = unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HResult;
        let mut out: *mut c_void = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(el.vtbl_entry(16));
            f(el.as_ptr(), pattern_id, &mut out)
        };
        if hr == S_OK { ComPtr::new(out) } else { None }
    }

    fn el_current_control_type(el: &ComPtr) -> Option<i32> {
        // [21] get_CurrentControlType(&retVal)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult;
        let mut val: i32 = 0;
        let hr = unsafe {
            let f: Fn = std::mem::transmute(el.vtbl_entry(21));
            f(el.as_ptr(), &mut val)
        };
        if hr == S_OK { Some(val) } else { None }
    }

    fn el_current_name(el: &ComPtr) -> Option<String> {
        // [23] get_CurrentName(&retVal)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut Bstr) -> HResult;
        let mut bstr: Bstr = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(el.vtbl_entry(23));
            f(el.as_ptr(), &mut bstr)
        };
        if hr != S_OK || bstr.is_null() {
            return None;
        }
        let guard = BstrGuard(bstr);
        Some(guard.to_string_clamped(512))
    }

    fn el_current_is_enabled(el: &ComPtr) -> bool {
        // [28] get_CurrentIsEnabled(&retVal)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut VariantBool) -> HResult;
        let mut val: VariantBool = 0;
        let hr = unsafe {
            let f: Fn = std::mem::transmute(el.vtbl_entry(28));
            f(el.as_ptr(), &mut val)
        };
        hr == S_OK && val != 0
    }

    fn el_current_is_offscreen(el: &ComPtr) -> bool {
        // [38] get_CurrentIsOffscreen(&retVal)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut VariantBool) -> HResult;
        let mut val: VariantBool = 0;
        let hr = unsafe {
            let f: Fn = std::mem::transmute(el.vtbl_entry(38));
            f(el.as_ptr(), &mut val)
        };
        hr == S_OK && val != 0
    }

    fn el_current_bounding_rect(el: &ComPtr) -> Option<Rect> {
        // [43] get_CurrentBoundingRectangle(&retVal)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut Rect) -> HResult;
        let mut rect = Rect::default();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(el.vtbl_entry(43));
            f(el.as_ptr(), &mut rect)
        };
        if hr == S_OK { Some(rect) } else { None }
    }

    // --- IUIAutomationElementArray ---

    fn arr_length(arr: &ComPtr) -> i32 {
        // [3] get_Length(&len)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult;
        let mut len: i32 = 0;
        let hr = unsafe {
            let f: Fn = std::mem::transmute(arr.vtbl_entry(3));
            f(arr.as_ptr(), &mut len)
        };
        if hr == S_OK && len > 0 { len.min(MAX_SCAN_ELEMENTS) } else { 0 }
    }

    fn arr_get_element(arr: &ComPtr, idx: i32) -> Option<ComPtr> {
        // [4] GetElement(index, &el)
        type Fn = unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HResult;
        let mut out: *mut c_void = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(arr.vtbl_entry(4));
            f(arr.as_ptr(), idx, &mut out)
        };
        if hr == S_OK { ComPtr::new(out) } else { None }
    }

    // --- IUIAutomationValuePattern / TextPattern / TextRange ---

    fn try_read_value_pattern(el: &ComPtr) -> Option<String> {
        let unk = el_get_current_pattern(el, UIA_VALUE_PATTERN_ID)?;
        let pat = unk.query_interface(&IID_IUI_AUTOMATION_VALUE_PATTERN)?;
        // [4] get_CurrentValue(&retVal)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut Bstr) -> HResult;
        let mut bstr: Bstr = null_mut();
        let hr = unsafe {
            let f: Fn = std::mem::transmute(pat.vtbl_entry(4));
            f(pat.as_ptr(), &mut bstr)
        };
        if hr != S_OK || bstr.is_null() {
            return None;
        }
        let guard = BstrGuard(bstr);
        Some(guard.to_string_clamped(MAX_UIA_READBACK_CHARS))
    }

    fn try_read_text_pattern(el: &ComPtr) -> Option<String> {
        let unk = el_get_current_pattern(el, UIA_TEXT_PATTERN_ID)?;
        let pat = unk.query_interface(&IID_IUI_AUTOMATION_TEXT_PATTERN)?;
        // [7] get_DocumentRange(&range)
        type RangeFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult;
        let mut range_ptr: *mut c_void = null_mut();
        let hr = unsafe {
            let f: RangeFn = std::mem::transmute(pat.vtbl_entry(7));
            f(pat.as_ptr(), &mut range_ptr)
        };
        if hr != S_OK {
            return None;
        }
        let range = ComPtr::new(range_ptr)?;
        // [12] GetText(maxLength, &retVal) — bounded to avoid unbounded allocation on huge docs
        type GetTextFn = unsafe extern "system" fn(*mut c_void, i32, *mut Bstr) -> HResult;
        let mut bstr: Bstr = null_mut();
        let hr2 = unsafe {
            let f: GetTextFn = std::mem::transmute(range.vtbl_entry(12));
            f(range.as_ptr(), MAX_UIA_READBACK_CHARS as i32, &mut bstr)
        };
        if hr2 != S_OK || bstr.is_null() {
            return None;
        }
        let guard = BstrGuard(bstr);
        Some(guard.to_string_clamped(MAX_UIA_READBACK_CHARS))
    }

    // --- IUIAutomationInvokePattern / TogglePattern (SDK-verified vtable slots) ---

    fn toggle_state_label(state: i32) -> &'static str {
        match state {
            0 => "off",
            1 => "on",
            2 => "indeterminate",
            _ => "unknown",
        }
    }

    fn toggle_current_state(pat: &ComPtr) -> Option<i32> {
        // [4] get_CurrentToggleState(&retVal)
        type Fn = unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult;
        let mut st: i32 = -1;
        let hr = unsafe {
            let f: Fn = std::mem::transmute(pat.vtbl_entry(4));
            f(pat.as_ptr(), &mut st)
        };
        if hr == S_OK { Some(st) } else { None }
    }

    fn try_toggle_element(el: &ComPtr, matched_name: String) -> Option<super::UiaActionOutcome> {
        let unk = el_get_current_pattern(el, UIA_TOGGLE_PATTERN_ID)?;
        let pat = unk.query_interface(&IID_IUI_AUTOMATION_TOGGLE_PATTERN)?;
        let before = toggle_current_state(&pat)?;
        // [3] Toggle()
        type ToggleFn = unsafe extern "system" fn(*mut c_void) -> HResult;
        let hr = unsafe {
            let f: ToggleFn = std::mem::transmute(pat.vtbl_entry(3));
            f(pat.as_ptr())
        };
        if hr != S_OK {
            return None;
        }
        let after = toggle_current_state(&pat).unwrap_or(before);
        Some(super::UiaActionOutcome {
            pattern: "toggle_pattern".into(),
            matched_name,
            before_state: format!("toggle={}", toggle_state_label(before)),
            after_state: format!("toggle={}", toggle_state_label(after)),
            state_changed: after != before,
        })
    }

    fn try_invoke_element(el: &ComPtr, matched_name: String) -> Option<super::UiaActionOutcome> {
        let unk = el_get_current_pattern(el, UIA_INVOKE_PATTERN_ID)?;
        let pat = unk.query_interface(&IID_IUI_AUTOMATION_INVOKE_PATTERN)?;
        let before_name = el_current_name(el).unwrap_or_else(|| matched_name.clone());
        // [3] Invoke()
        type InvokeFn = unsafe extern "system" fn(*mut c_void) -> HResult;
        let hr = unsafe {
            let f: InvokeFn = std::mem::transmute(pat.vtbl_entry(3));
            f(pat.as_ptr())
        };
        if hr != S_OK {
            return None;
        }
        let after_name = el_current_name(el).unwrap_or_else(|| before_name.clone());
        let changed = after_name.trim() != before_name.trim();
        Some(super::UiaActionOutcome {
            pattern: "invoke_pattern".into(),
            matched_name,
            before_state: format!("name={}", before_name.trim()),
            after_state: format!("name={}", after_name.trim()),
            state_changed: changed,
        })
    }

    /// Find a visible, enabled control in the active foreground window by accessible name
    /// and execute it via native COM `TogglePattern` (preferred for verifiable state delta)
    /// or `InvokePattern` — zero blind coordinate clicks.
    pub fn invoke_or_toggle_uia_control_sync(
        target_name: &str,
    ) -> Result<Option<super::UiaActionOutcome>, NativeUiaError> {
        let needle_lower = target_name.trim().to_lowercase();
        if needle_lower.is_empty() || needle_lower.len() > 80 {
            return Ok(None);
        }
        let _com = ComGuard::init_mta()?;
        let uia = create_uia()?;
        let Some(win) = active_window_from_hwnd_or_focus(&uia) else {
            return Ok(None);
        };
        let Some(cond) = uia_create_true_condition(&uia) else {
            return Ok(None);
        };
        let Some(arr) = el_find_all(&win, TREE_SCOPE_DESCENDANTS, &cond) else {
            return Ok(None);
        };
        let len = arr_length(&arr);
        let mut best_el: Option<(ComPtr, String)> = None;
        for i in 0..len {
            let Some(el) = arr_get_element(&arr, i) else { continue };
            if el_current_is_offscreen(&el) || !el_current_is_enabled(&el) {
                continue;
            }
            let Some(name) = el_current_name(&el) else { continue };
            let Some(is_exact) = match_name_score(&name, &needle_lower) else { continue };
            if is_exact {
                let clean_name = name.trim().to_string();
                if let Some(res) = try_toggle_element(&el, clean_name.clone()) {
                    return Ok(Some(res));
                }
                if let Some(res) = try_invoke_element(&el, clean_name) {
                    return Ok(Some(res));
                }
                continue;
            }
            if best_el.is_none() {
                best_el = Some((el, name.trim().to_string()));
            }
        }
        if let Some((el, clean_name)) = best_el {
            if let Some(res) = try_toggle_element(&el, clean_name.clone()) {
                return Ok(Some(res));
            }
            if let Some(res) = try_invoke_element(&el, clean_name) {
                return Ok(Some(res));
            }
        }
        Ok(None)
    }

    // --- Shared window resolution ---

    fn active_window_from_hwnd_or_focus(uia: &ComPtr) -> Option<ComPtr> {
        let fg_hwnd = nexus_computer::capture_foreground_window()
            .ok()
            .map(|w| w.hwnd)
            .unwrap_or(0);
        if fg_hwnd != 0 {
            if let Some(el) = uia_element_from_handle(uia, fg_hwnd) {
                return Some(el);
            }
        }
        let focused = uia_get_focused(uia)?;
        let walker = uia_control_view_walker(uia)?;
        let root = uia_get_root(uia);
        let mut cur = focused;
        for _ in 0..MAX_PARENT_WALK {
            let Some(parent) = walker_get_parent(&walker, &cur) else {
                break;
            };
            if let Some(ref r) = root {
                if uia_compare_elements(uia, &parent, r) {
                    break;
                }
            }
            cur = parent;
        }
        Some(cur)
    }

    fn doc_or_edit_condition(uia: &ComPtr) -> Option<ComPtr> {
        let doc = uia_create_property_condition_i4(uia, UIA_CONTROL_TYPE_PROPERTY_ID, UIA_DOCUMENT_CONTROL_TYPE_ID)?;
        let edit = uia_create_property_condition_i4(uia, UIA_CONTROL_TYPE_PROPERTY_ID, UIA_EDIT_CONTROL_TYPE_ID)?;
        uia_create_or_condition(uia, &doc, &edit)
    }

    // Keep unused warning away from `null` helper
    #[allow(dead_code)]
    fn _assert_variant_size() {
        let _: [u8; 24] = [0u8; std::mem::size_of::<Variant>()];
        let _ = null::<u8>();
    }

    // --- Public native entry points ---

    pub fn find_via_ui_automation(target_name: &str) -> Result<Option<(String, i32, i32, i32, i32)>, NativeUiaError> {
        let clean = target_name.trim();
        if clean.is_empty() || clean.len() > 80 {
            return Ok(None);
        }
        let needle_lower = clean.to_lowercase();

        let _com = ComGuard::init_mta()?;
        let uia = create_uia()?;

        let Some(focused) = uia_get_focused(&uia) else {
            return Ok(None);
        };
        let mut root = focused;
        if let Some(walker) = uia_raw_view_walker(&uia) {
            for _ in 0..MAX_PARENT_WALK {
                let Some(parent) = walker_get_parent(&walker, &root) else {
                    break;
                };
                let ct = el_current_control_type(&parent).unwrap_or(0);
                let pname = el_current_name(&parent).unwrap_or_default();
                if ct == UIA_PANE_CONTROL_TYPE_ID && pname.starts_with("Desktop") {
                    break;
                }
                if ct == UIA_WINDOW_CONTROL_TYPE_ID {
                    root = parent;
                    break;
                }
                root = parent;
            }
        }

        let Some(cond) = uia_create_true_condition(&uia) else {
            return Ok(None);
        };
        let Some(arr) = el_find_all(&root, TREE_SCOPE_DESCENDANTS, &cond) else {
            return Ok(None);
        };
        let len = arr_length(&arr);
        let mut best: Option<(String, i32, i32, i32, i32)> = None;
        for i in 0..len {
            let Some(el) = arr_get_element(&arr, i) else { continue };
            if el_current_is_offscreen(&el) || !el_current_is_enabled(&el) {
                continue;
            }
            let Some(name) = el_current_name(&el) else { continue };
            let Some(is_exact) = match_name_score(&name, &needle_lower) else { continue };
            let Some(rect) = el_current_bounding_rect(&el) else { continue };
            let Some((cx, cy, w, h)) = rect_center_size(rect.left, rect.top, rect.right, rect.bottom) else {
                continue;
            };
            if is_exact {
                return Ok(Some((name.trim().to_string(), cx, cy, w, h)));
            }
            if best.is_none() {
                best = Some((name.trim().to_string(), cx, cy, w, h));
            }
        }
        Ok(best)
    }

    pub fn verify_uia_control_present(query: &str, alt: &str) -> Result<Option<(String, String)>, NativeUiaError> {
        let q = query.trim().to_lowercase();
        let a = alt.trim().to_lowercase();
        if q.is_empty() && a.is_empty() {
            return Ok(None);
        }

        let _com = ComGuard::init_mta()?;
        let uia = create_uia()?;
        let Some(win) = active_window_from_hwnd_or_focus(&uia) else {
            return Ok(None);
        };
        let win_title = el_current_name(&win).unwrap_or_default();
        let Some(cond) = uia_create_true_condition(&uia) else {
            return Ok(None);
        };
        let Some(arr) = el_find_all(&win, TREE_SCOPE_DESCENDANTS, &cond) else {
            return Ok(None);
        };
        let len = arr_length(&arr);
        for i in 0..len {
            let Some(el) = arr_get_element(&arr, i) else { continue };
            if !el_current_is_enabled(&el) || el_current_is_offscreen(&el) {
                continue;
            }
            let ct = el_current_control_type(&el).unwrap_or(0);
            if ct == UIA_EDIT_CONTROL_TYPE_ID {
                continue;
            }
            let Some(name) = el_current_name(&el) else { continue };
            let trimmed = name.trim();
            if trimmed.is_empty() {
                continue;
            }
            let low = trimmed.to_lowercase();
            if (!q.is_empty() && low.contains(&q)) || (!a.is_empty() && low.contains(&a)) {
                return Ok(Some((win_title, trimmed.to_string())));
            }
        }
        Ok(None)
    }

    pub fn snapshot_uia_controls_sync(
        max_items: usize,
    ) -> Result<Option<(String, Vec<crate::universal_skill::UiElement>)>, NativeUiaError> {
        let cap = max_items.clamp(1, crate::universal_skill::MAX_SNAPSHOT_ITEMS);

        let _com = ComGuard::init_mta()?;
        let uia = create_uia()?;
        let Some(win) = active_window_from_hwnd_or_focus(&uia) else {
            return Ok(None);
        };
        let win_title = el_current_name(&win).unwrap_or_default();
        let Some(cond) = uia_create_true_condition(&uia) else {
            return Ok(None);
        };
        let Some(arr) = el_find_all(&win, TREE_SCOPE_DESCENDANTS, &cond) else {
            return Ok(None);
        };
        let len = arr_length(&arr);
        let mut elements = Vec::with_capacity(cap.min(len as usize));
        for i in 0..len {
            if elements.len() >= cap {
                break;
            }
            let Some(el) = arr_get_element(&arr, i) else { continue };
            if !el_current_is_enabled(&el) || el_current_is_offscreen(&el) {
                continue;
            }
            let ct_id = el_current_control_type(&el).unwrap_or(0);
            let ct_name = control_type_name(ct_id);
            if !is_snapshot_control_type(ct_name) {
                continue;
            }
            let Some(name) = el_current_name(&el) else { continue };
            let trimmed = name.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some(rect) = el_current_bounding_rect(&el) else { continue };
            let Some((cx, cy, w, h)) = rect_center_size(rect.left, rect.top, rect.right, rect.bottom) else {
                continue;
            };
            elements.push(crate::universal_skill::UiElement {
                id: format!("uia_{}", elements.len()),
                role: ct_name.to_string(),
                name: trimmed.to_string(),
                x: cx,
                y: cy,
                width: w,
                height: h,
                enabled: true,
                source: crate::universal_skill::ObservationSource::UiAutomation,
            });
        }
        Ok(Some((win_title, elements)))
    }

    pub fn find_uia_edit_control_sync() -> Result<Option<crate::universal_skill::UiElement>, NativeUiaError> {
        let _com = ComGuard::init_mta()?;
        let uia = create_uia()?;
        let Some(win) = active_window_from_hwnd_or_focus(&uia) else {
            return Ok(None);
        };
        let Some(cond) = doc_or_edit_condition(&uia) else {
            return Ok(None);
        };
        let Some(arr) = el_find_all(&win, TREE_SCOPE_DESCENDANTS, &cond) else {
            return Ok(None);
        };
        let len = arr_length(&arr);
        for i in 0..len {
            let Some(el) = arr_get_element(&arr, i) else { continue };
            if !el_current_is_enabled(&el) || el_current_is_offscreen(&el) {
                continue;
            }
            let Some(rect) = el_current_bounding_rect(&el) else { continue };
            let Some((cx, cy, w, h)) = rect_center_size(rect.left, rect.top, rect.right, rect.bottom) else {
                continue;
            };
            let ct_id = el_current_control_type(&el).unwrap_or(UIA_EDIT_CONTROL_TYPE_ID);
            let role = match ct_id {
                UIA_DOCUMENT_CONTROL_TYPE_ID => "Document",
                _ => "Edit",
            };
            let name = el_current_name(&el).unwrap_or_default().trim().to_string();
            return Ok(Some(crate::universal_skill::UiElement {
                id: "uia_edit_0".into(),
                role: role.into(),
                name,
                x: cx,
                y: cy,
                width: w,
                height: h,
                enabled: true,
                source: crate::universal_skill::ObservationSource::UiAutomation,
            }));
        }
        Ok(None)
    }

    pub fn read_uia_edit_value_sync() -> Result<Option<String>, NativeUiaError> {
        let _com = ComGuard::init_mta()?;
        let uia = create_uia()?;
        let Some(win) = active_window_from_hwnd_or_focus(&uia) else {
            return Ok(None);
        };
        let Some(cond) = doc_or_edit_condition(&uia) else {
            return Ok(None);
        };
        let Some(arr) = el_find_all(&win, TREE_SCOPE_DESCENDANTS, &cond) else {
            return Ok(None);
        };
        let len = arr_length(&arr);
        for i in 0..len {
            let Some(el) = arr_get_element(&arr, i) else { continue };
            if !el_current_is_enabled(&el) || el_current_is_offscreen(&el) {
                continue;
            }
            // Prefer ValuePattern first (full doc), then bounded TextPattern.DocumentRange.GetText.
            if let Some(val) = try_read_value_pattern(&el) {
                return Ok(Some(val));
            }
            if let Some(txt) = try_read_text_pattern(&el) {
                return Ok(Some(txt));
            }
        }
        Ok(None)
    }
}

#[cfg(windows)]
pub use win::{
    find_uia_edit_control_sync, find_via_ui_automation, invoke_or_toggle_uia_control_sync,
    read_uia_edit_value_sync, snapshot_uia_controls_sync, verify_uia_control_present,
};

#[cfg(not(windows))]
pub fn invoke_or_toggle_uia_control_sync(
    _target_name: &str,
) -> Result<Option<UiaActionOutcome>, NativeUiaError> {
    Ok(None)
}

#[cfg(not(windows))]
pub fn find_via_ui_automation(_target_name: &str) -> Result<Option<(String, i32, i32, i32, i32)>, NativeUiaError> {
    Ok(None)
}

#[cfg(not(windows))]
pub fn verify_uia_control_present(_query: &str, _alt: &str) -> Result<Option<(String, String)>, NativeUiaError> {
    Ok(None)
}

#[cfg(not(windows))]
pub fn snapshot_uia_controls_sync(
    _max_items: usize,
) -> Result<Option<(String, Vec<crate::universal_skill::UiElement>)>, NativeUiaError> {
    Ok(None)
}

#[cfg(not(windows))]
pub fn find_uia_edit_control_sync() -> Result<Option<crate::universal_skill::UiElement>, NativeUiaError> {
    Ok(None)
}

#[cfg(not(windows))]
pub fn read_uia_edit_value_sync() -> Result<Option<String>, NativeUiaError> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_type_mapping_and_snapshot_filter() {
        assert_eq!(control_type_name(50004), "Edit");
        assert_eq!(control_type_name(50030), "Document");
        assert_eq!(control_type_name(50000), "Button");
        assert_eq!(control_type_name(59999), "");
        assert!(is_snapshot_control_type("Edit"));
        assert!(is_snapshot_control_type("Button"));
        assert!(!is_snapshot_control_type("Document"));
        assert!(!is_snapshot_control_type(""));
    }

    #[test]
    fn rect_center_size_rejects_empty_and_computes_center() {
        assert_eq!(rect_center_size(10, 20, 110, 70), Some((60, 45, 100, 50)));
        assert_eq!(rect_center_size(10, 20, 10, 70), None);
        assert_eq!(rect_center_size(10, 20, 110, 15), None);
    }

    #[test]
    fn clamp_readback_chars_respects_unicode_boundaries() {
        let s = "ab🙂cd".to_string();
        assert_eq!(clamp_readback_chars(s.clone(), 10), "ab🙂cd");
        assert_eq!(clamp_readback_chars(s.clone(), 3), "ab🙂");
        assert_eq!(clamp_readback_chars(s, 0), "");
    }

    #[test]
    fn match_name_score_prefers_exact_then_substring() {
        assert_eq!(match_name_score("Play", "play"), Some(true));
        assert_eq!(match_name_score("Play Next", "play"), Some(false));
        assert_eq!(match_name_score("Pause", "play"), None);
        assert_eq!(match_name_score("   ", "play"), None);
    }
}
