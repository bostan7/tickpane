//! Markdown notes, such as an Obsidian vault, as a task source: reading and
//! editing task lines in the format of the Obsidian Tasks plugin (`line`),
//! the dates in them (`date`), repeating tasks (`recur`) and the notes
//! folder's ignore patterns (`glob`) are pure: no files, no clock, no
//! settings, so that every rule can be tested on strings alone.
//!
//! Around them: the folder on disk (`files`: walking, reading, writing a note
//! whole and at once), what is known of it (`index`: each note's tasks and
//! ids, and what the engine was told), changes worked out on a note's text
//! (`write`), noticing changes (`watch`) and the PC's calendar (`clock`). The
//! source itself is `source::markdown`.

pub mod clock;
// The line format's public API is the milestone's contract; a few of its
// parts (`Date::add_days`, `is_fence`, `Rule`'s accessors) serve only tests.
#[cfg_attr(not(test), allow(dead_code))]
pub mod date;
pub mod files;
pub mod glob;
pub mod index;
#[cfg_attr(not(test), allow(dead_code))]
pub mod line;
#[cfg_attr(not(test), allow(dead_code))]
pub mod recur;
pub mod watch;
pub mod write;

#[cfg(test)]
pub mod testdir;
