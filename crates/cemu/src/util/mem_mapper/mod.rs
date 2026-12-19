//! `src/util/MemMapper`
pub mod mem_mapper;
#[cfg(windows)]
mod mem_mapper_win;
#[cfg(not(windows))]
compile_error!("MemMapperUnix.cpp is not ported yet (shocora builds on Windows only)");
