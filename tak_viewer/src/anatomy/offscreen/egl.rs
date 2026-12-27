//! Linux off-screen contexts. Mesa supplies the off-screen UI. Anatomy stays on the
//! processor worker. Load EGL only for the first of them, never at viewer startup.
use super::*;
use std::sync::OnceLock;
type Handle = *mut c_void;
type Current = unsafe extern "C" fn(Handle, Handle, Handle, Handle) -> u32;
type Destroy = unsafe extern "C" fn(Handle, Handle) -> u32;

/// EGL hands every caller in the process the same surfaceless display, and ending it ends the
/// contexts of all threads. So it is opened once and stays open until the process ends.
struct Egl {
    display: usize, // The handle as a number, so that threads can share it.
    bind: unsafe extern "C" fn(u32) -> u32,
    create: unsafe extern "C" fn(Handle, Handle, Handle, *const i32) -> Handle,
    lookup: unsafe extern "C" fn(*const libc::c_char) -> *const c_void,
    current: Current,
    destroy: Destroy,
}

impl Egl {
    fn get() -> Result<&'static Self, String> {
        static EGL: OnceLock<Result<Egl, String>> = OnceLock::new();
        // SAFETY: called once. Other threads wait for the result.
        EGL.get_or_init(|| unsafe { Self::open() }).as_ref().map_err(Clone::clone)
    }

    unsafe fn open() -> Result<Self, String> {
        // SAFETY: system EGL 1.5 ABI. The library stays loaded for the life of the process,
        // including the painter's final destructors.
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
        let mut egl = Self {
            display: 0,
            bind: get!("eglBindAPI", unsafe extern "C" fn(u32) -> u32),
            create: get!(
                "eglCreateContext",
                unsafe extern "C" fn(Handle, Handle, Handle, *const i32) -> Handle
            ),
            lookup: get!(
                "eglGetProcAddress",
                unsafe extern "C" fn(*const libc::c_char) -> *const c_void
            ),
            current: get!("eglMakeCurrent", Current),
            destroy: get!("eglDestroyContext", Destroy),
        };
        let nil = ptr::null_mut();
        let display = platform(0x31DD, nil, ptr::null()); // EGL_PLATFORM_SURFACELESS_MESA
        if display.is_null() || init(display, nil.cast(), nil.cast()) == 0 {
            return Err("EGL surfaceless display unavailable".into());
        }
        egl.display = display as usize;
        Ok(egl)
    }
}

/// One context of the thread that made it. The raw handle keeps it from moving to another thread.
pub(super) struct Native {
    egl: &'static Egl,
    context: Handle,
}

impl Native {
    pub(super) unsafe fn new() -> Result<(Self, glow::Context), String> {
        // Mesa configless core 3.2, no window or pbuffer.
        Self::version(3, 2)
    }

    unsafe fn version(major: i32, minor: i32) -> Result<(Self, glow::Context), String> {
        let egl = Egl::get()?;
        let (display, nil) = (egl.display as Handle, ptr::null_mut());
        if (egl.bind)(0x30A2) == 0 { // OpenGL, chosen for each thread.
            return Err("EGL OpenGL API unavailable".into());
        }
        let attributes = [0x3098, major, 0x30FB, minor, 0x30FD, 1, 0x3038];
        let context = (egl.create)(display, nil, nil, attributes.as_ptr());
        if context.is_null() {
            return Err("EGL core context unavailable".into());
        }
        // From here `drop` releases it, also when a later step fails.
        let native = Self { egl, context };
        if (egl.current)(display, nil, nil, context) == 0 {
            return Err("EGL core context cannot be made current".into());
        }
        let gl = glow::Context::from_loader_function(|name| (egl.lookup)(CString::new(name).unwrap().as_ptr()));
        Ok((native, gl))
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        // SAFETY: on the thread that made it, after painter destruction. The display stays.
        unsafe {
            let (display, nil) = (self.egl.display as Handle, ptr::null_mut());
            (self.egl.current)(display, nil, nil, nil);
            (self.egl.destroy)(display, self.context);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Context;
    use super::*;

    fn nothing_current() -> bool {
        // SAFETY: EGL is loaded by then. It only asks for the context of this thread.
        unsafe {
            let ask = (Egl::get().unwrap().lookup)(c"eglGetCurrentContext".as_ptr());
            std::mem::transmute::<*const c_void, unsafe extern "C" fn() -> Handle>(ask)().is_null()
        }
    }

    #[test]
    fn a_failed_or_ended_context_leaves_nothing_current() {
        // SAFETY: no other context is in use on this test thread.
        unsafe { assert!(Native::version(99, 0).is_err()); }
        assert!(nothing_current());
        let gl = Context::new([4, 4]).unwrap();
        assert!(!nothing_current());
        drop(gl);
        assert!(nothing_current());
    }

    /// All tests of one process share the display. A context that ends must not take it from another
    /// thread that is just opening or drawing.
    #[test]
    fn contexts_open_draw_and_end_on_many_threads_at_once() {
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8u8).map(|thread| {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    for round in 0..25u8 {
                        let gl = Context::new([4, 4]).map_err(|e| format!("thread {thread} round {round}: {e}"))?;
                        let color = [thread * 30, round * 10, 200, 255];
                        // SAFETY: the context of this thread, with its own target bound.
                        unsafe {
                            let [r, g, b, a] = color.map(|c| f32::from(c) / 255.);
                            gl.gl.clear_color(r, g, b, a);
                            gl.gl.clear(glow::COLOR_BUFFER_BIT);
                            gl.gl.finish();
                        }
                        let seen = gl.image().pixels[5].to_array();
                        if seen != color {
                            return Err(format!("thread {thread} round {round}: drew {color:?}, read {seen:?}"));
                        }
                        drop(gl);
                        if !nothing_current() {
                            return Err(format!("thread {thread} round {round}: still current"));
                        }
                    }
                    Ok(())
                })
            }).collect();
            let failed: Vec<String> = threads.into_iter().filter_map(|t| t.join().unwrap().err()).collect();
            assert!(failed.is_empty(), "{failed:#?}");
        });
    }
}
