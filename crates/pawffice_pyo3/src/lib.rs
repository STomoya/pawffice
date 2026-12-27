//! Python binding for pawffice, imported as `pawffice._core`.
//!
//! The docstrings here are for `help()`. Editors show the ones in `_core.pyi`, and a test compares
//! them.

use std::path::{Path, PathBuf};

use pawffice_core::Error as FileError;
use pawffice_pptx::{Error, Options};
use pyo3::exceptions::{PyException, PyIndexError, PyOSError, PyOverflowError, PyValueError};
use pyo3::prelude::*;
use pyo3::{IntoPyObjectExt, create_exception};

create_exception!(
    pawffice,
    OfficeError,
    PyException,
    "The file has no usable document."
);
create_exception!(
    pawffice,
    EncryptedError,
    OfficeError,
    "The file is password-protected."
);

/// Reads an Office file as a graph.
///
/// Args:
///     path: The file to read.
///     pages: Numbers of the pages to read, starting at 1. Reads all pages by default.
///
/// Returns:
///     The graph, with the pages in the order of the file.
///
/// Raises:
///     OfficeError: The file has no usable document.
///     EncryptedError: The file is password-protected.
///     IndexError: The file has no page with one of the numbers in `pages`.
///     OSError: The file cannot be opened, for example a `FileNotFoundError`.
#[pyfunction]
#[pyo3(signature = (path, *, pages=None))]
fn read(py: Python<'_>, path: PathBuf, pages: Option<&Bound<'_, PyAny>>) -> PyResult<Graph> {
    let options = options(py, pages)?;
    py.detach(|| pawffice_pptx::read_path(&path, &options))
        .map(Graph)
        .map_err(|error| to_python(error, Some(&path)))
}

/// Reads the content of an Office file as a graph.
///
/// Args:
///     data: The content of the file.
///     pages: Numbers of the pages to read, starting at 1. Reads all pages by default.
///
/// Returns:
///     The graph, with the pages in the order of the file.
///
/// Raises:
///     OfficeError: The data has no usable document.
///     EncryptedError: The file is password-protected.
///     IndexError: The file has no page with one of the numbers in `pages`.
#[pyfunction]
#[pyo3(signature = (data, *, pages=None))]
fn read_bytes(py: Python<'_>, data: &[u8], pages: Option<&Bound<'_, PyAny>>) -> PyResult<Graph> {
    let options = options(py, pages)?;
    py.detach(|| pawffice_pptx::read_bytes(data, &options))
        .map(Graph)
        .map_err(|error| to_python(error, None))
}

fn options(py: Python<'_>, pages: Option<&Bound<'_, PyAny>>) -> PyResult<Options> {
    let pages = pages.map(|pages| pages.extract()).transpose();
    let pages = pages.map_err(|error: PyErr| {
        // No file has a page with a negative or a huge number.
        if error.is_instance_of::<PyOverflowError>(py) {
            PyIndexError::new_err("a page number is negative or too large")
        } else {
            error
        }
    })?;
    Ok(Options {
        pages,
        ..Options::default()
    })
}

fn to_python(error: Error, path: Option<&Path>) -> PyErr {
    match error {
        Error::File(FileError::Io(error)) => match (error.raw_os_error(), path) {
            // Python picks the subclass from the number, which Windows expects in fourth place.
            (Some(code), Some(path)) => {
                PyOSError::new_err((code, error.to_string(), path.to_path_buf(), code))
            }
            _ => error.into(),
        },
        Error::File(FileError::Encrypted) => EncryptedError::new_err(error.to_string()),
        Error::PageOutOfRange { .. } => PyIndexError::new_err(error.to_string()),
        _ => OfficeError::new_err(error.to_string()),
    }
}

/// The content of one file.
#[pyclass(frozen, module = "pawffice")]
struct Graph(pawffice_core::Graph);

#[pymethods]
impl Graph {
    /// Problems with no page to attach to, such as a page that is missing from the file.
    ///
    /// The other problems are in `warnings` of each page, in the JSON and in the dictionary.
    #[getter]
    fn warnings(&self) -> Vec<GraphWarning> {
        let warnings = self.0.warnings.iter();
        warnings
            .map(|warning| GraphWarning {
                code: warning.code.to_string(),
                message: warning.message.clone(),
                part: warning.part.clone(),
            })
            .collect()
    }

    /// Returns the graph as JSON on one line, so that it fits JSON Lines.
    fn to_json(&self, py: Python<'_>) -> PyResult<String> {
        py.detach(|| self.0.to_json())
            .map_err(|error| PyValueError::new_err(error.to_string()))
    }

    /// Returns the graph as dictionaries and lists, with the same content as the JSON.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        py.import("json")?
            .call_method1("loads", (self.to_json(py)?,))
    }

    /// Returns one Mermaid flowchart for each page.
    fn to_mermaid(&self, py: Python<'_>) -> Vec<Mermaid> {
        let diagrams = py.detach(|| self.0.to_mermaid()).into_iter();
        diagrams
            .map(|diagram| Mermaid {
                page: diagram.page,
                text: diagram.text,
                nodes_left_out: diagram.nodes_left_out,
                edges_left_out: diagram.edges_left_out,
            })
            .collect()
    }
}

/// A problem that loses some content but leaves the rest of the file readable.
#[pyclass(frozen, get_all, module = "pawffice")]
struct GraphWarning {
    /// What kind of problem it is. Never changes, unlike `message`.
    code: String,
    /// The problem in words.
    message: String,
    /// Name of the part inside the file that has the problem.
    part: Option<String>,
}

#[pymethods]
impl GraphWarning {
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let quote = |value: Bound<'_, PyAny>| value.repr().map(|text| text.to_string());
        Ok(format!(
            "GraphWarning(code={}, message={}, part={})",
            quote(self.code.as_str().into_bound_py_any(py)?)?,
            quote(self.message.as_str().into_bound_py_any(py)?)?,
            quote(self.part.as_deref().into_bound_py_any(py)?)?,
        ))
    }
}

/// One page as a Mermaid flowchart. It is a summary of the page, and only the JSON has everything.
#[pyclass(frozen, get_all, module = "pawffice")]
struct Mermaid {
    /// Number of the page, starting at 1.
    page: usize,
    /// The diagram.
    text: String,
    /// Number of nodes that are not in the diagram, because no edge in it leads to them.
    nodes_left_out: usize,
    /// Number of edges that are not in the diagram, mostly because one of their ends is unresolved.
    edges_left_out: usize,
}

#[pymodule]
mod _core {
    #[pymodule_export]
    #[allow(non_upper_case_globals)]
    const __version__: &str = env!("CARGO_PKG_VERSION");

    #[pymodule_export]
    use super::{EncryptedError, Graph, GraphWarning, Mermaid, OfficeError, read, read_bytes};
}
