//! Gathering module files.

use std::{
    error::Error,
    fmt::{self, Display, Formatter},
    fs, io,
    path::{Path, PathBuf},
};

use ds::arena::SideArena;
use ident::Ident;
use irs::{Module, ModuleId, Package};

/// Errors that can arise from [`gather_modules()`].
#[derive(Debug)]
pub enum GatherError {
    InvalidSourcePath,
    /// A file or directory can't be found.
    NotFound(PathBuf),
    /// A file or directory has a non-unicode name.
    NotUnicode(PathBuf),
    /// Some other IO error occured.
    IO(io::Error),
}

impl Display for GatherError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSourcePath => {
                "source path must be a directory or a file with the .ptn extension".fmt(f)
            }
            Self::NotFound(path) => write!(f, "file {} not found", path.display()),
            Self::NotUnicode(path) => write!(f, "path \"{path:?}\" contains invalid unicode"),
            Self::IO(error) => error.fmt(f),
        }
    }
}

impl Error for GatherError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::IO(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for GatherError {
    fn from(value: io::Error) -> Self {
        Self::IO(value)
    }
}

/// Finds modules starting from a path and gathers them into a [`Package`] and corresponding file paths.
///
/// The path should either be a directory containing a `root.ptn` file, or a standalone file with the `ptn` extension.
///
/// # Errors
/// Returns an error if any of the following occur:
/// - Any file or directory encountered has a non-unicode name
/// - The path doesn't exist
/// - The path is a directory and doesn't contain a `root.ptn` file
/// - The path is a file that doesn't have the `ptn` extension
/// - A module folder doesn't contain a `ptn` file with the same name as the folder
/// - An [`io::Error`] occured while traversing the filesystem
pub fn gather_modules(path: &Path) -> Result<(Package, SideArena<ModuleId, PathBuf>), GatherError> {
    let name = match path.file_prefix().unwrap().to_str() {
        Some(str) => str.to_owned(),
        None => return Err(GatherError::NotUnicode(path.to_path_buf())),
    };

    let mut package = Package::new(name);
    let mut paths = SideArena::new();

    let file_type = match fs::metadata(path) {
        Ok(md) => md.file_type(),
        Err(err) => {
            let err = match err.kind() {
                io::ErrorKind::NotFound => GatherError::NotFound(path.to_path_buf()),
                _ => GatherError::IO(err),
            };
            return Err(err);
        }
    };

    if file_type.is_dir() {
        gather_dir(package.root(), path, &mut package, &mut paths)?;
    } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == "ptn") {
        paths.insert(package.root(), path.to_path_buf());
    } else {
        return Err(GatherError::InvalidSourcePath);
    };

    Ok((package, paths))
}

/// `path` is assumed to exist. If it does not exist, this function may panic, or later compilation may panic.
fn gather_module(
    path: PathBuf,
    parent: ModuleId,
    package: &mut Package,
    paths: &mut SideArena<ModuleId, PathBuf>,
) -> Result<Option<ModuleId>, GatherError> {
    debug_assert!(path.exists());

    if path == paths[parent] {
        return Ok(None);
    }

    let file_type = fs::metadata(&path)?.file_type();
    let is_dir = if file_type.is_dir() {
        true
    } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == "ptn") {
        false
    } else {
        return Ok(None);
    };

    let Some(name) = path.file_prefix().unwrap().to_str() else {
        return Err(GatherError::NotUnicode(path));
    };

    let module = package.insert(Module::new(Ident::new(name), parent));

    if is_dir {
        gather_dir(module, &path, package, paths)?;
    } else {
        paths.insert(module, path);
    }

    Ok(Some(module))
}

fn gather_dir(
    module: ModuleId,
    dir_path: &Path,
    package: &mut Package,
    paths: &mut SideArena<ModuleId, PathBuf>,
) -> Result<(), GatherError> {
    let path = {
        let name = package.get(module).name;
        let mut path = dir_path.join(&*name.str());
        path.set_extension("ptn");
        path
    };
    if !path.exists() {
        return Err(GatherError::NotFound(path));
    }
    paths.insert(module, path);

    let mut children = Vec::new();
    for entry in fs::read_dir(dir_path)? {
        if let Some(child) = gather_module(entry?.path(), module, package, paths)? {
            children.push(child);
        }
    }
    package.get_mut(module).children = children;

    Ok(())
}
