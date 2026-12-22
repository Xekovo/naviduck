//! Test-only helpers shared by headless UI tests. Never linked into the app.

use std::time::{Duration, Instant};

use std::path::Path;
use std::sync::Arc;

use gpui_kit::{
    AnyWindowHandle, App, Entity, HeadlessAppContext, Render, Task, TestAppContext, Window,
    WindowOptions,
};
use naviduck_db::{ConnectParams, connect, runtime};
use naviduck_sqlite::SqliteDriver;

/// Polls an already-completed GPUI task (for example after `run_until_parked`).
pub fn ready<T: 'static>(task: Task<T>) -> T {
    use std::future::Future as _;
    let mut task = std::pin::pin!(task);
    match task
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    {
        std::task::Poll::Ready(output) => output,
        std::task::Poll::Pending => panic!("the task has not finished; run the executor first"),
    }
}

/// Opens a window in a [`TestAppContext`] and drives the executor until the handle is ready.
pub fn open_window<V: Render>(
    cx: &mut TestAppContext,
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    let opening = cx.update(|cx| gpui_kit::open_window(options, cx, build));
    cx.run_until_parked();
    ready(opening).unwrap()
}

/// Opens a window in a [`HeadlessAppContext`] and drives the executor until the handle is ready.
pub fn open_headless_window<V: Render>(
    cx: &mut HeadlessAppContext,
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    let opening = cx.update(|cx| gpui_kit::open_window(options, cx, build));
    cx.run_until_parked();
    ready(opening).unwrap()
}

/// Runs the app and the tokio driver until `done`, or fails after ten seconds.
/// The 20 ms sleep lets driver threads make progress; `run_until_parked` alone
/// would spin without giving them time.
pub fn wait(cx: &mut TestAppContext, what: &str, done: impl Fn(&mut TestAppContext) -> bool) {
    wait_with(
        cx,
        what,
        Duration::from_secs(10),
        Duration::from_millis(20),
        false,
        done,
    );
}

/// Same loop with explicit budget and clock policy. `advance_clock` is needed
/// by dialog animations, which only move when headless time advances.
pub fn wait_with(
    cx: &mut TestAppContext,
    what: &str,
    timeout: Duration,
    tick: Duration,
    advance_clock: bool,
    done: impl Fn(&mut TestAppContext) -> bool,
) {
    let deadline = Instant::now() + timeout;
    while !done(cx) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        cx.run_until_parked();
        if advance_clock {
            cx.executor().advance_clock(tick);
        }
        std::thread::sleep(tick);
    }
}

/// Runs `statements` against a SQLite file and returns the last result set's rows.
pub fn sql(file: &Path, statements: &str) -> Vec<Vec<Option<String>>> {
    runtime::runtime().block_on(async {
        let params = ConnectParams {
            file: Some(file.to_path_buf()),
            create_new: !file.exists(),
            ..Default::default()
        };
        let mut session = connect(Arc::new(SqliteDriver::default()), params)
            .await
            .unwrap();
        let sets = session
            .relational()
            .unwrap()
            .execute(statements)
            .await
            .unwrap();
        session.close().await.unwrap();
        sets.into_iter()
            .last()
            .map(|set| set.rows)
            .unwrap_or_default()
    })
}

pub mod doc;
pub mod kv;
