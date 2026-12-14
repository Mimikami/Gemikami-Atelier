use std::ffi::{c_char, c_int, c_void, CStr, CString};
use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{VirtualProtect, PAGE_READWRITE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RgssVariant {
    Xp,    // RGSS10* (Ruby 1.8)
    Vx,    // RGSS20* (Ruby 1.8)
    VxAce, // RGSS30* (Ruby 1.9)
    MkxpZ, // mkxp-z (Ruby 3.x)
}

impl RgssVariant {
    pub fn label(self) -> &'static str {
        match self {
            Self::Xp => "RGSS1 (XP)",
            Self::Vx => "RGSS2 (VX)",
            Self::VxAce => "RGSS3 (VXAce)",
            Self::MkxpZ => "mkxp-z",
        }
    }
}

pub type RubyValue = usize;

#[cfg(target_pointer_width = "64")]
pub const RUBY_QNIL: RubyValue = 0x08;
#[cfg(target_pointer_width = "32")]
pub const RUBY_QNIL: RubyValue = 0x04;

pub struct RgssEvalBinding {
    pub variant: RgssVariant,
    pub module: HMODULE,
    rgss_eval: Option<unsafe extern "C" fn(*const c_char) -> i32>,
    rb_eval_protect: Option<unsafe extern "C" fn(*const c_char, *mut c_int) -> RubyValue>,
    rb_define_global_fn: Option<unsafe extern "C" fn(*const c_char, *const c_void, c_int)>,
    rb_str_new2: Option<unsafe extern "C" fn(*const c_char) -> RubyValue>,
    rb_string_value_cstr: Option<unsafe extern "C" fn(*mut RubyValue) -> *const c_char>,
}

unsafe impl Send for RgssEvalBinding {}
unsafe impl Sync for RgssEvalBinding {}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl RgssEvalBinding {
    pub fn detect_loaded() -> Option<Self> {
        let candidates: &[(&str, RgssVariant)] = &[
            ("RGSS301.dll", RgssVariant::VxAce),
            ("RGSS300.dll", RgssVariant::VxAce),
            ("RGSS202E.dll", RgssVariant::Vx),
            ("RGSS202J.dll", RgssVariant::Vx),
            ("RGSS200E.dll", RgssVariant::Vx),
            ("RGSS104E.dll", RgssVariant::Xp),
            ("RGSS103J.dll", RgssVariant::Xp),
            ("RGSS102E.dll", RgssVariant::Xp),
            ("RGSS102J.dll", RgssVariant::Xp),
            ("x64-msvcrt-ruby310.dll", RgssVariant::MkxpZ),
            ("x64-msvcrt-ruby300.dll", RgssVariant::MkxpZ),
        ];

        for &(dll_name, variant) in candidates {
            let wide = to_wide_null(dll_name);
            let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
            if !module.is_null() {
                unsafe {
                    let rgss_eval = GetProcAddress(module, b"RGSSEval\0".as_ptr())
                        .map(|f| std::mem::transmute(f));
                    let rb_eval_protect = GetProcAddress(module, b"rb_eval_string_protect\0".as_ptr())
                        .map(|f| std::mem::transmute(f));
                    let rb_define_global_fn =
                        GetProcAddress(module, b"rb_define_global_function\0".as_ptr())
                            .map(|f| std::mem::transmute(f));
                    let rb_str_new2 = GetProcAddress(module, b"rb_str_new2\0".as_ptr())
                        .or_else(|| GetProcAddress(module, b"rb_str_new_cstr\0".as_ptr()))
                        .map(|f| std::mem::transmute(f));
                    let rb_string_value_cstr =
                        GetProcAddress(module, b"rb_string_value_cstr\0".as_ptr())
                            .map(|f| std::mem::transmute(f));

                    if rgss_eval.is_some() || rb_eval_protect.is_some() {
                        return Some(Self {
                            variant,
                            module,
                            rgss_eval,
                            rb_eval_protect,
                            rb_define_global_fn,
                            rb_str_new2,
                            rb_string_value_cstr,
                        });
                    }
                }
            }
        }
        None
    }

    pub unsafe fn define_global_function(
        &self,
        name: &str,
        func: *const c_void,
        argc: i32,
    ) -> bool {
        let Some(def_fn) = self.rb_define_global_fn else {
            return false;
        };
        let Ok(c_name) = CString::new(name) else {
            return false;
        };
        def_fn(c_name.as_ptr(), func, argc);
        true
    }

    pub unsafe fn make_ruby_string(&self, s: &str) -> RubyValue {
        let Some(str_fn) = self.rb_str_new2 else {
            return RUBY_QNIL;
        };
        let Ok(cs) = CString::new(s) else {
            return RUBY_QNIL;
        };
        str_fn(cs.as_ptr())
    }

    pub unsafe fn read_ruby_string(&self, mut val: RubyValue) -> Option<String> {
        let cstr_fn = self.rb_string_value_cstr?;
        let ptr = cstr_fn(&mut val);
        if ptr.is_null() {
            return None;
        }
        CStr::from_ptr(ptr).to_str().ok().map(|s| s.to_string())
    }

    /// Evaluates a Ruby snippet. MUST only be called from the RGSS main thread.
    pub unsafe fn eval_on_main_thread(&self, code: &str) -> Result<(), String> {
        let c_code = CString::new(code).map_err(|e| e.to_string())?;
        if let Some(f) = self.rb_eval_protect {
            let mut state: c_int = 0;
            let _ = f(c_code.as_ptr(), &mut state);
            if state != 0 {
                return Err(format!("Ruby exception state={state}"));
            }
            return Ok(());
        }
        if let Some(f) = self.rgss_eval {
            let rc = f(c_code.as_ptr());
            if rc != 0 {
                return Err(format!("RGSSEval returned {rc}"));
            }
            return Ok(());
        }
        Err("no Ruby eval entrypoint resolved".to_string())
    }
}

/// Zero-dependency PE IAT patcher for unpacked `Game.exe` with strict `SizeOfImage` bounds checks.
pub unsafe fn patch_iat_in_module(
    module: HMODULE,
    func_name: &str,
    hook_fn: *const c_void,
    orig_out: *mut *const c_void,
) -> bool {
    if module.is_null() {
        return false;
    }
    let base = module as *const u8;
    let dos_magic = std::ptr::read_unaligned(base as *const u16);
    if dos_magic != 0x5A4D {
        return false;
    }
    let e_lfanew = std::ptr::read_unaligned(base.add(0x3C) as *const u32) as usize;
    if e_lfanew < 64 || e_lfanew >= 0x10000 {
        return false;
    }
    let pe_sig = std::ptr::read_unaligned(base.add(e_lfanew) as *const u32);
    if pe_sig != 0x0000_4550 {
        return false;
    }

    let opt_off = e_lfanew + 24;
    let opt_magic = std::ptr::read_unaligned(base.add(opt_off) as *const u16);
    // DataDirectory[1] (Import Table): offset 96 + 8 (PE32) or 112 + 8 (PE32+)
    let import_dir_off = match opt_magic {
        0x10B => opt_off + 96 + 8,
        0x20B => opt_off + 112 + 8,
        _ => return false,
    };
    let size_of_image = std::ptr::read_unaligned(base.add(opt_off + 56) as *const u32) as usize;
    if size_of_image <= opt_off + 128 {
        return false;
    }
    let import_rva = std::ptr::read_unaligned(base.add(import_dir_off) as *const u32) as usize;

    #[repr(C)]
    struct ImportDesc {
        original_first_thunk: u32,
        time_date_stamp: u32,
        forwarder_chain: u32,
        name: u32,
        first_thunk: u32,
    }

    let desc_sz = std::mem::size_of::<ImportDesc>();
    if import_rva == 0 || import_rva + desc_sz > size_of_image {
        return false;
    }

    let ptr_sz = std::mem::size_of::<usize>();
    let mut desc_rva = import_rva;
    while desc_rva + desc_sz <= size_of_image {
        let desc = base.add(desc_rva) as *const ImportDesc;
        if (*desc).name == 0 || ((*desc).name as usize) >= size_of_image {
            break;
        }
        // Never fall back to first_thunk: at runtime it holds resolved VAs, not RVAs.
        if (*desc).original_first_thunk == 0 {
            desc_rva += desc_sz;
            continue;
        }
        let oft_rva = (*desc).original_first_thunk as usize;
        let ft_rva = (*desc).first_thunk as usize;
        if oft_rva >= size_of_image || ft_rva >= size_of_image {
            desc_rva += desc_sz;
            continue;
        }

        let mut idx = 0usize;
        while oft_rva + (idx + 1) * ptr_sz <= size_of_image
            && ft_rva + (idx + 1) * ptr_sz <= size_of_image
        {
            let oft = base.add(oft_rva + idx * ptr_sz) as *const usize;
            let ft = base.add(ft_rva + idx * ptr_sz) as *mut usize;
            let thunk = *oft;
            if thunk == 0 {
                break;
            }
            let ordinal_bit = 1usize << (usize::BITS - 1);
            if (thunk & ordinal_bit) == 0 {
                let name_rva = thunk.saturating_add(2);
                if name_rva < size_of_image {
                    let name_ptr = base.add(name_rva) as *const c_char;
                    if let Ok(name) = CStr::from_ptr(name_ptr).to_str() {
                        if name == func_name {
                            let mut old_prot: u32 = 0;
                            if VirtualProtect(
                                ft as *const c_void,
                                ptr_sz,
                                PAGE_READWRITE,
                                &mut old_prot,
                            ) != 0
                            {
                                if !orig_out.is_null() && (*orig_out).is_null() {
                                    *orig_out = *ft as *const c_void;
                                }
                                *ft = hook_fn as usize;
                                VirtualProtect(
                                    ft as *const c_void,
                                    ptr_sz,
                                    old_prot,
                                    &mut old_prot,
                                );
                                return true;
                            }
                        }
                    }
                }
            }
            idx += 1;
        }
        desc_rva += desc_sz;
    }
    false
}

#[cfg(test)]
mod qnil_tests {
    use super::RUBY_QNIL;

    #[test]
    fn ruby_qnil_matches_pointer_width() {
        let expected = if std::mem::size_of::<usize>() == 8 { 8 } else { 4 };
        assert_eq!(RUBY_QNIL, expected);
    }
}
