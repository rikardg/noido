//! The functions of `Native.kt`. They turn arguments and results into the
//! types of the other side, and leave the rest to [`Book`] and [`handles`].

use std::any::Any;
use std::path::Path;

use jni::errors::ErrorPolicy;
use jni::objects::{JByteBuffer, JClass, JFloatArray, JString};
use jni::strings::JNIString;
use jni::{Env, EnvUnowned, jni_mangle, jni_str};
use noido_engine::{PixelRect, Rgba8Image};

use crate::{Book, Screen, handles, typography_for};

/// Throws an `IOException` with the message.
struct Throw;

impl Throw {
    fn throw<T: Default>(env: &mut Env<'_>, why: &str) -> jni::errors::Result<T> {
        // `throw_new` gives an error once it has thrown. Without that, or
        // with an exception there already, Java sees that one.
        let _ = env.throw_new(jni_str!("java/io/IOException"), JNIString::new(why));
        Ok(T::default())
    }
}

impl<T: Default> ErrorPolicy<T, Failure> for Throw {
    type Captures<'unowned: 'native, 'native> = ();

    fn on_error<'unowned: 'native, 'native>(
        env: &mut Env<'unowned>,
        _: &mut (),
        why: Failure,
    ) -> jni::errors::Result<T> {
        Self::throw(env, &why.0)
    }

    fn on_panic<'unowned: 'native, 'native>(
        env: &mut Env<'unowned>,
        _: &mut (),
        _: Box<dyn Any + Send + 'static>,
    ) -> jni::errors::Result<T> {
        Self::throw(env, "something went wrong in noido")
    }
}

/// Why a call failed.
struct Failure(String);

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self(why)
    }
}

impl From<jni::errors::Error> for Failure {
    fn from(why: jni::errors::Error) -> Self {
        Self(why.to_string())
    }
}

/// A number that Kotlin gives as an `Int` or that must not be negative.
fn count<T: TryFrom<i32>>(number: i32) -> Result<T, Failure> {
    T::try_from(number).map_err(|_| Failure("a number is negative".into()))
}

/// Draws an image of up to `width` × `height` pixels into `to`.
fn draw(
    env: &Env<'_>,
    (width, height): (u32, u32),
    to: &JByteBuffer<'_>,
    drawn: impl FnOnce() -> Result<Rgba8Image, String>,
) -> Result<i64, Failure> {
    let room = env.get_direct_buffer_capacity(to)?;
    // Before the page is drawn, which may take long.
    if (room as u64) < u64::from(width) * u64::from(height) * 4 {
        return Err(Failure("the buffer is too small for the page".into()));
    }
    let image = drawn()?;
    let start = env.get_direct_buffer_address(to)?;
    // SAFETY: a direct buffer has `room` bytes from `start` for as long as
    // Java holds it, which is until this call returns. `Document.kt` lets
    // no other thread use the buffer meanwhile.
    #[allow(unsafe_code)]
    let buffer = unsafe { std::slice::from_raw_parts_mut(start, room) };
    Ok(handles::hand_over(&image, buffer)?)
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn open<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    path: JString<'local>,
    width: f64,
    height: f64,
    inset_top: f64,
    inset_bottom: f64,
) -> i64 {
    env.with_env(|env| -> Result<_, Failure> {
        let path = path.try_to_string(env)?;
        let typography = typography_for(&Screen {
            width,
            height,
            inset_top,
            inset_bottom,
        });
        Ok(handles::add(Book::open(Path::new(&path), &typography)?))
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn close<'local>(mut env: EnvUnowned<'local>, _: JClass<'local>, handle: i64) {
    env.with_env(|_| -> Result<_, Failure> {
        handles::close(handle);
        Ok(())
    })
    .resolve::<Throw>()
}

/// The width and height of each page in turn, in points.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn page_sizes<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    handle: i64,
) -> JFloatArray<'local> {
    env.with_env(|env| -> Result<_, Failure> {
        let book = handles::book(handle)?;
        let sides: Vec<f32> = (book.page_sizes().iter())
            .flat_map(|size| [size.width, size.height])
            .collect();
        let array = JFloatArray::new(env, sides.len())?;
        array.set_region(env, 0, &sides)?;
        Ok(array)
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn draw_page<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    handle: i64,
    page: i32,
    width: i32,
    height: i32,
    to: JByteBuffer<'local>,
) -> i64 {
    env.with_env(|env| -> Result<_, Failure> {
        let book = handles::book(handle)?;
        let (page, width, height) = (count(page)?, count(width)?, count(height)?);
        draw(env, (width, height), &to, || {
            book.draw_page(page, width, height)
        })
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn draw_part<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    handle: i64,
    page: i32,
    scale: f32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    to: JByteBuffer<'local>,
) -> i64 {
    env.with_env(|env| -> Result<_, Failure> {
        let book = handles::book(handle)?;
        let page = count(page)?;
        let part = PixelRect {
            x: count(x)?,
            y: count(y)?,
            width: count(width)?,
            height: count(height)?,
        };
        draw(env, (part.width, part.height), &to, || {
            book.draw_part(page, scale, part)
        })
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn release_memory<'local>(mut env: EnvUnowned<'local>, _: JClass<'local>, handle: i64) {
    env.with_env(|_| -> Result<_, Failure> {
        // A closed book has none.
        if let Ok(book) = handles::book(handle) {
            book.release_memory();
        }
        Ok(())
    })
    .resolve::<Throw>()
}
