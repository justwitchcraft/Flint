//! Flint on Android. The screens are written in Java, and everything about notes happens here,
//! with the same code as on a computer.

// Not everything that the window needs is needed here.
#![allow(dead_code)]

#[path = "../../../src/buffer.rs"]
mod buffer;
#[path = "../../../src/common.rs"]
mod common;
#[path = "../../../src/date.rs"]
mod date;
#[path = "../../../src/find.rs"]
mod find;
#[path = "../../../src/fit.rs"]
mod fit;
#[path = "../../../src/history.rs"]
mod history;
#[path = "../../../src/md.rs"]
mod md;
#[path = "../../../src/merge.rs"]
mod merge;
#[path = "../../../src/moves.rs"]
mod moves;
#[path = "../../../src/names.rs"]
mod names;
#[path = "../../../src/obsidian.rs"]
mod obsidian;
#[path = "../../../src/props.rs"]
mod props;
#[path = "../../../src/render.rs"]
mod render;
#[path = "../../../src/repeat.rs"]
mod repeat;
#[path = "../../../src/search.rs"]
mod search;
#[path = "../../../src/start.rs"]
mod start;
#[allow(unused_imports)]
#[path = "../../../src/sync/mod.rs"]
mod sync;
#[path = "../../../src/system.rs"]
mod system;
#[path = "../../../src/tasks.rs"]
mod tasks;
#[path = "../../../src/vault.rs"]
mod vault;
#[path = "../../../src/watch.rs"]
mod watch;

mod book;
mod edit;
mod look;
mod write;

use jni::JNIEnv;
use jni::objects::{JByteArray, JClass};
use jni::sys::{jbyteArray, jint, jintArray};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::null_mut;

fn text(env: &JNIEnv, bytes: &JByteArray) -> String {
    let bytes = env.convert_byte_array(bytes).unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Does what a JSON object asks for, and answers with another one.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_flint_Core_call(
    env: JNIEnv,
    _: JClass,
    ask: JByteArray,
) -> jbyteArray {
    let ask = text(&env, &ask);
    let answer = catch_unwind(AssertUnwindSafe(|| book::call(&ask)))
        .unwrap_or_else(|_| r#"{"error":"Something went wrong inside of Flint"}"#.to_owned());
    env.byte_array_from_slice(answer.as_bytes()).map_or(null_mut(), |a| a.into_raw())
}

/// How the lines of a note look while the cursor is between two places. See [`look::lines`].
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_flint_Core_look(
    env: JNIEnv,
    _: JClass,
    note: JByteArray,
    from: jint,
    to: jint,
) -> jintArray {
    let note = text(&env, &note);
    let cursor = usize::try_from(from).ok().zip(usize::try_from(to).ok());
    let lines = catch_unwind(|| look::lines(&note, cursor)).unwrap_or_default();
    let made = env.new_int_array(lines.len() as i32).and_then(|out| {
        env.set_int_array_region(&out, 0, &lines)?;
        Ok(out.into_raw())
    });
    made.unwrap_or(null_mut())
}
