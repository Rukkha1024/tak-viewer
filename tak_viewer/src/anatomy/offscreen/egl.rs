//! Linux stress probe. Mesa supplies the off-screen UI. Anatomy stays on the
//! processor worker. Load EGL only for this command, never at viewer startup.
use super::*;
type Handle = *mut c_void;
type Current = unsafe extern "C" fn(Handle, Handle, Handle, Handle) -> u32;
type Destroy = unsafe extern "C" fn(Handle, Handle) -> u32;
type Terminate = unsafe extern "C" fn(Handle) -> u32;

pub(super) struct Native {
    display: Handle,
    context: Handle,
    current: Current,
    destroy: Destroy,
    terminate: Terminate,
}

impl Native {
    pub(super) unsafe fn new() -> Result<(Self, glow::Context), String> {
        // SAFETY: system EGL 1.5 ABI. Keep the library loaded for the life of
        // this diagnostic process, including the painter's final destructors.
        let lib = libc::dlopen(c"libEGL.so.1".as_ptr(), libc::RTLD_NOW);
        if lib.is_null() {
            return Err("No EGL runtime".into());
        }
        macro_rules! get {
            ($name:literal, $ty:ty) => {{
                let p = libc::dlsym(lib, concat!($name, "\0").as_ptr().cast());
                if p.is_null() {
                    return Err(format!("Missing {}", $name));
                }
                std::mem::transmute::<Handle, $ty>(p)
            }};
        }
        let platform = get!(
            "eglGetPlatformDisplay",
            unsafe extern "C" fn(u32, Handle, *const isize) -> Handle
        );
        let init = get!(
            "eglInitialize",
            unsafe extern "C" fn(Handle, *mut i32, *mut i32) -> u32
        );
        let bind = get!("eglBindAPI", unsafe extern "C" fn(u32) -> u32);
        let create = get!(
            "eglCreateContext",
            unsafe extern "C" fn(Handle, Handle, Handle, *const i32) -> Handle
        );
        let lookup = get!(
            "eglGetProcAddress",
            unsafe extern "C" fn(*const libc::c_char) -> *const c_void
        );
        let current = get!("eglMakeCurrent", Current);
        let destroy = get!("eglDestroyContext", Destroy);
        let terminate = get!("eglTerminate", Terminate);
        let nil = ptr::null_mut();
        let display = platform(0x31DD, nil, ptr::null()); // EGL_PLATFORM_SURFACELESS_MESA
        if display.is_null() || init(display, nil.cast(), nil.cast()) == 0 {
            return Err("EGL surfaceless display unavailable".into());
        }
        let mut native = Self {
            display,
            context: nil,
            current,
            destroy,
            terminate,
        };
        if bind(0x30A2) == 0 {
            return Err("EGL OpenGL API unavailable".into());
        }
        // Mesa configless core 3.2, no window or pbuffer.
        native.context = create(
            display,
            nil,
            nil,
            [0x3098, 3, 0x30FB, 2, 0x30FD, 1, 0x3038].as_ptr(),
        );
        if native.context.is_null() || current(display, nil, nil, native.context) == 0 {
            return Err("EGL core context unavailable".into());
        }
        let gl = glow::Context::from_loader_function(|name| lookup(CString::new(name).unwrap().as_ptr()));
        Ok((native, gl))
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        // SAFETY: release on the same thread, after painter destruction.
        unsafe {
            let nil = ptr::null_mut();
            if !self.context.is_null() {
                (self.current)(self.display, nil, nil, nil);
                (self.destroy)(self.display, self.context);
            }
            (self.terminate)(self.display);
        }
    }
}
