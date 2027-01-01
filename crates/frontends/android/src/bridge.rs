//! The functions of `Native.kt`. They turn arguments and results into the
//! types of the other side, and leave the rest to [`Book`] and [`handles`].

use std::any::Any;
use std::path::Path;

use jni::errors::ErrorPolicy;
use jni::objects::{JByteBuffer, JClass, JFloatArray, JObjectArray, JString};
use jni::strings::JNIString;
use jni::{Env, EnvUnowned, jni_mangle, jni_str};
use noido_engine::{PixelRect, Rgba8Image};

use crate::{Book, Origin, Screen, Shelf, handles, typography_for};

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

/// A string that may be null.
fn optional(env: &Env<'_>, string: &JString<'_>) -> Result<Option<String>, Failure> {
    if string.is_null() {
        return Ok(None);
    }
    Ok(Some(string.try_to_string(env)?))
}

/// Kotlin's clock, which could be set to before 1970.
fn time(now: i64) -> u64 {
    now.try_into().unwrap_or(0)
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

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn title<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    handle: i64,
) -> JString<'local> {
    env.with_env(|env| -> Result<_, Failure> {
        match handles::book(handle)?.title() {
            Some(title) => Ok(env.new_string(title)?),
            None => Ok(JString::default()),
        }
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn open_shelf<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    path: JString<'local>,
) -> i64 {
    env.with_env(|env| -> Result<_, Failure> {
        let path = path.try_to_string(env)?;
        Ok(handles::add_shelf(Shelf::at(Path::new(&path))?))
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn begin_copy<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    now: i64,
) -> JString<'local> {
    env.with_env(|env| -> Result<_, Failure> {
        let begun = handles::shelf(shelf)?.begin(time(now))?;
        let path = begun
            .to_str()
            .ok_or_else(|| Failure("a path isn't text".into()))?;
        Ok(env.new_string(path)?)
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn finish_copy<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    begun: JString<'local>,
    title: JString<'local>,
    name: JString<'local>,
    link: JString<'local>,
    from_other_app: bool,
    changed: i64,
    now: i64,
) -> JString<'local> {
    env.with_env(|env| -> Result<_, Failure> {
        let begun = begun.try_to_string(env)?;
        let title = optional(env, &title)?;
        let origin = Origin {
            name: optional(env, &name)?,
            link: optional(env, &link)?,
            from_other_app,
            // 0 if it isn't known.
            changed: changed.try_into().ok().filter(|&changed| changed > 0),
        };
        let shelf = handles::shelf(shelf)?;
        let id = shelf.finish(Path::new(&begun), title, origin, time(now))?;
        Ok(env.new_string(id)?)
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn give_up_copy<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    begun: JString<'local>,
) {
    env.with_env(|env| -> Result<_, Failure> {
        let begun = begun.try_to_string(env)?;
        handles::shelf(shelf)?.give_up(Path::new(&begun));
        Ok(())
    })
    .resolve::<Throw>()
}

/// `rows` one after the other.
fn table<'local, const COLUMNS: usize>(
    env: &mut Env<'local>,
    rows: Vec<[String; COLUMNS]>,
) -> Result<JObjectArray<'local, JString<'local>>, Failure> {
    let array = JObjectArray::<JString>::new(env, COLUMNS * rows.len(), JString::null())?;
    for (at, field) in rows.into_iter().flatten().enumerate() {
        let field = env.new_string(field)?;
        array.set_element(env, at, &field)?;
    }
    Ok(array)
}

/// The depth, whether it is unfolded, the title, and where it goes, for each
/// heading in turn. The last is empty if it goes nowhere.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn outline<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    handle: i64,
) -> JObjectArray<'local, JString<'local>> {
    env.with_env(|env| -> Result<_, Failure> {
        let headings = handles::book(handle)?.outline()?;
        let rows = headings.into_iter().map(|heading| {
            [
                heading.depth.to_string(),
                heading.open.to_string(),
                heading.title,
                heading
                    .goes
                    .map(|goes| goes.to_string())
                    .unwrap_or_default(),
            ]
        });
        table(env, rows.collect())
    })
    .resolve::<Throw>()
}

/// Where each link of a page is and where it goes, in turn. An area is its
/// left, top, width and height, in points; a link has one for each line.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn links<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    handle: i64,
    page: i32,
) -> JObjectArray<'local, JString<'local>> {
    env.with_env(|env| -> Result<_, Failure> {
        let links = handles::book(handle)?.links(count(page)?)?;
        let rows = links.into_iter().map(|link| {
            let sides = (link.areas.iter())
                .flat_map(|area| [area.x, area.y, area.width, area.height])
                .map(|side| side.to_string());
            [sides.collect::<Vec<_>>().join(" "), link.goes.to_string()]
        });
        table(env, rows.collect())
    })
    .resolve::<Throw>()
}

/// The id, title, size, time of last reading, progress and whether another
/// app sent it, of each document in turn. The progress is empty before a
/// place was saved.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn entries<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
) -> JObjectArray<'local, JString<'local>> {
    env.with_env(|env| -> Result<_, Failure> {
        let entries = handles::shelf(shelf)?.entries();
        let rows = entries.into_iter().map(|entry| {
            [
                entry.id,
                entry.title,
                entry.bytes.to_string(),
                entry.last_read.to_string(),
                entry.progress.map(|it| it.to_string()).unwrap_or_default(),
                entry.from_other_app.to_string(),
            ]
        });
        table(env, rows.collect())
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn folder<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| -> Result<_, Failure> {
        let folder = handles::shelf(shelf)?.folder(&id.try_to_string(env)?)?;
        let path = folder
            .to_str()
            .ok_or_else(|| Failure("a path isn't text".into()))?;
        Ok(env.new_string(path)?)
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn read_now<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
    now: i64,
) {
    env.with_env(|env| -> Result<_, Failure> {
        let id = id.try_to_string(env)?;
        Ok(handles::shelf(shelf)?.read_now(&id, time(now))?)
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn remove<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
) {
    env.with_env(|env| -> Result<_, Failure> {
        let id = id.try_to_string(env)?;
        Ok(handles::shelf(shelf)?.remove(&id)?)
    })
    .resolve::<Throw>()
}

/// A place in the document as text to save.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn place_at<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    handle: i64,
    page: i32,
    y: f32,
) -> JString<'local> {
    env.with_env(|env| -> Result<_, Failure> {
        let place = handles::book(handle)?.place_at(count(page)?, y);
        Ok(env.new_string(place)?)
    })
    .resolve::<Throw>()
}

/// The page of a saved place and the height on it, or null.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn find_place<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    handle: i64,
    saved: JString<'local>,
) -> JFloatArray<'local> {
    env.with_env(|env| -> Result<_, Failure> {
        let saved = saved.try_to_string(env)?;
        let Some((page, y)) = handles::book(handle)?.find_place(&saved) else {
            return Ok(JFloatArray::default());
        };
        let array = JFloatArray::new(env, 2)?;
        // A float holds every page number up to 16 million.
        array.set_region(env, 0, &[page as f32, y])?;
        Ok(array)
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn set_place<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
    place: JString<'local>,
    progress: f32,
) {
    env.with_env(|env| -> Result<_, Failure> {
        let (id, place) = (id.try_to_string(env)?, place.try_to_string(env)?);
        Ok(handles::shelf(shelf)?.set_place(&id, &place, progress)?)
    })
    .resolve::<Throw>()
}

/// The place that was saved last, or null.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn place<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| -> Result<_, Failure> {
        match handles::shelf(shelf)?.place(&id.try_to_string(env)?) {
            Some(place) => Ok(env.new_string(place)?),
            None => Ok(JString::default()),
        }
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn is_turned<'local>(mut env: EnvUnowned<'local>, _: JClass<'local>, handle: i64) -> bool {
    env.with_env(|_| -> Result<_, Failure> { Ok(handles::book(handle)?.is_turned()) })
        .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn set_turning<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
    turning: bool,
) {
    env.with_env(|env| -> Result<_, Failure> {
        let id = id.try_to_string(env)?;
        Ok(handles::shelf(shelf)?.set_turning(&id, turning)?)
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn set_on_its_side<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
    way: JString<'local>,
) {
    env.with_env(|env| -> Result<_, Failure> {
        let id = id.try_to_string(env)?;
        let way = way.try_to_string(env)?;
        Ok(handles::shelf(shelf)?.set_on_its_side(&id, &way)?)
    })
    .resolve::<Throw>()
}

/// What the reader chose for a screen on its side, or null.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn on_its_side<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| -> Result<_, Failure> {
        let id = id.try_to_string(env)?;
        match handles::shelf(shelf)?.on_its_side(&id) {
            Some(way) => Ok(env.new_string(way)?),
            None => Ok(JString::default()),
        }
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn set_first_alone<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
    alone: bool,
) {
    env.with_env(|env| -> Result<_, Failure> {
        let id = id.try_to_string(env)?;
        Ok(handles::shelf(shelf)?.set_first_alone(&id, alone)?)
    })
    .resolve::<Throw>()
}

/// 1 if the first page has no other beside it, 0 if it has, and -1 before
/// the reader chose.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn first_alone<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
) -> i32 {
    env.with_env(|env| -> Result<_, Failure> {
        let id = id.try_to_string(env)?;
        Ok(handles::shelf(shelf)?
            .first_alone(&id)
            .map_or(-1, i32::from))
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn set_zooms<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
    upright: f32,
    on_its_side: f32,
    two_pages: f32,
) {
    env.with_env(|env| -> Result<_, Failure> {
        let id = id.try_to_string(env)?;
        Ok(handles::shelf(shelf)?.set_zooms(&id, upright, on_its_side, two_pages)?)
    })
    .resolve::<Throw>()
}

/// The zooms that were saved last, upright, on its side and for two pages,
/// or null.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn zooms<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
) -> JFloatArray<'local> {
    env.with_env(|env| -> Result<_, Failure> {
        let id = id.try_to_string(env)?;
        let Some(zooms) = handles::shelf(shelf)?.zooms(&id) else {
            return Ok(JFloatArray::default());
        };
        let array = JFloatArray::new(env, zooms.len())?;
        array.set_region(env, 0, &zooms)?;
        Ok(array)
    })
    .resolve::<Throw>()
}

/// 1 for turning pages, 0 for scrolling, and -1 before the reader chose.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn turning<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
) -> i32 {
    env.with_env(|env| -> Result<_, Failure> {
        let turning = handles::shelf(shelf)?.turning(&id.try_to_string(env)?);
        Ok(turning.map_or(-1, i32::from))
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn keep<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
) {
    env.with_env(|env| -> Result<_, Failure> {
        let id = id.try_to_string(env)?;
        Ok(handles::shelf(shelf)?.keep(&id)?)
    })
    .resolve::<Throw>()
}

/// The link to the file and the date of its last known version, or null.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn original<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
) -> JObjectArray<'local, JString<'local>> {
    env.with_env(|env| -> Result<_, Failure> {
        let id = id.try_to_string(env)?;
        match handles::shelf(shelf)?.original(&id) {
            Some((link, changed)) => table(env, vec![[link, changed.to_string()]]),
            None => Ok(JObjectArray::default()),
        }
    })
    .resolve::<Throw>()
}

#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn pass_over<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
    changed: i64,
) {
    env.with_env(|env| -> Result<_, Failure> {
        let id = id.try_to_string(env)?;
        Ok(handles::shelf(shelf)?.pass_over(&id, time(changed))?)
    })
    .resolve::<Throw>()
}

/// Whether the contents of the copy are others than those of the document.
#[jni_mangle("io.github.rikardg.noido.Native")]
pub fn replace<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    shelf: i64,
    id: JString<'local>,
    begun: JString<'local>,
    changed: i64,
) -> bool {
    env.with_env(|env| -> Result<_, Failure> {
        let (id, begun) = (id.try_to_string(env)?, begun.try_to_string(env)?);
        Ok(handles::shelf(shelf)?.replace(&id, Path::new(&begun), time(changed))?)
    })
    .resolve::<Throw>()
}

/// The page, left, top, width and height of each line of `words` in the file
/// at `path`, for the tests of the app.
#[cfg(feature = "stories")]
#[jni_mangle("io.github.rikardg.noido.Words")]
#[allow(clippy::too_many_arguments)]
pub fn find<'local>(
    mut env: EnvUnowned<'local>,
    _: JClass<'local>,
    path: JString<'local>,
    width: f64,
    height: f64,
    inset_top: f64,
    inset_bottom: f64,
    words: JString<'local>,
) -> JFloatArray<'local> {
    env.with_env(|env| -> Result<_, Failure> {
        let (path, words) = (path.try_to_string(env)?, words.try_to_string(env)?);
        let typography = typography_for(&Screen {
            width,
            height,
            inset_top,
            inset_bottom,
        });
        let book = Book::open(Path::new(&path), &typography)?;
        let lines: Vec<f32> = (crate::stories::lines_of(&book, &words)?.iter())
            .flat_map(|(page, at)| [*page as f32, at.x, at.y, at.width, at.height])
            .collect();
        let array = JFloatArray::new(env, lines.len())?;
        array.set_region(env, 0, &lines)?;
        Ok(array)
    })
    .resolve::<Throw>()
}
