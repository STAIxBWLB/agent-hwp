//! Feeding a child's stdin without a pipe deadlock (#204).
//!
//! Writing all input with `write_all` and only then calling `wait_with_output` deadlocks once
//! the child fills its stdout or stderr pipe before it has read all of its stdin: the child
//! blocks writing output nobody reads, and the test blocks writing input the child no longer
//! reads. macOS pipes buffer 64 KiB, so the hang shows there first. `feed_and_wait` writes the
//! input on a thread while `wait_with_output` drains stdout and stderr.

use std::io::Write as _;
use std::process::{Child, Output};

/// Writes `input` to the child's piped stdin on a thread, closes it, and waits for the child
/// while collecting its output. A broken pipe (the child exited without reading everything) is
/// left to the caller's assertions on the output. Any other write error panics.
pub fn feed_and_wait<T>(mut child: Child, input: T) -> Output
where
    T: AsRef<[u8]> + Send + 'static,
{
    let mut stdin = child.stdin.take().expect("child stdin must be piped");
    let writer = std::thread::spawn(move || {
        let written = stdin.write_all(input.as_ref());
        drop(stdin);
        drop(input);
        written
    });
    let output = child.wait_with_output().expect("wait for child");
    match writer.join().expect("stdin writer thread") {
        Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => {
            panic!("writing child stdin failed: {error}")
        }
        _ => {}
    }
    output
}
