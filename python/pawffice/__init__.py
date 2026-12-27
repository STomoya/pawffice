"""Read Office files as a graph: shapes become nodes, and arrows become edges."""

from pawffice._core import (
    EncryptedError,
    Graph,
    GraphWarning,
    Mermaid,
    OfficeError,
    __version__,
    read,
    read_bytes,
)

__all__ = [
    'EncryptedError',
    'Graph',
    'GraphWarning',
    'Mermaid',
    'OfficeError',
    '__version__',
    'read',
    'read_bytes',
]
