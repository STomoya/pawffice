from collections.abc import Sequence
from os import PathLike
from typing import Literal, NotRequired, TypeAlias, TypedDict, final

__version__: str

def read(path: str | PathLike[str], *, pages: Sequence[int] | None = None) -> Graph:
    """Reads an Office file as a graph.

    Args:
        path: The file to read.
        pages: Numbers of the pages to read, starting at 1. Reads all pages by default.

    Returns:
        The graph, with the pages in the order of the file.

    Raises:
        OfficeError: The file has no usable document.
        EncryptedError: The file is password-protected.
        IndexError: The file has no page with one of the numbers in `pages`.
        OSError: The file cannot be opened, for example a `FileNotFoundError`.
    """

def read_bytes(data: bytes, *, pages: Sequence[int] | None = None) -> Graph:
    """Reads the content of an Office file as a graph.

    Args:
        data: The content of the file.
        pages: Numbers of the pages to read, starting at 1. Reads all pages by default.

    Returns:
        The graph, with the pages in the order of the file.

    Raises:
        OfficeError: The data has no usable document.
        EncryptedError: The file is password-protected.
        IndexError: The file has no page with one of the numbers in `pages`.
    """

class OfficeError(Exception):
    """The file has no usable document."""

class EncryptedError(OfficeError):
    """The file is password-protected."""

@final
class Graph:
    """The content of one file."""

    @property
    def warnings(self) -> list[GraphWarning]:
        """Problems with no page to attach to, such as a page that is missing from the file.

        The other problems are in `warnings` of each page, in the JSON and in the dictionary.
        """

    def to_json(self) -> str:
        """Returns the graph as JSON on one line, so that it fits JSON Lines."""

    def to_dict(self) -> GraphDict:
        """Returns the graph as dictionaries and lists, with the same content as the JSON."""

    def to_mermaid(self) -> list[Mermaid]:
        """Returns one Mermaid flowchart for each page."""

@final
class GraphWarning:
    """A problem that loses some content but leaves the rest of the file readable."""

    @property
    def code(self) -> str:
        """What kind of problem it is. Never changes, unlike `message`."""

    @property
    def message(self) -> str:
        """The problem in words."""

    @property
    def part(self) -> str | None:
        """Name of the part inside the file that has the problem."""

@final
class Mermaid:
    """One page as a Mermaid flowchart. It is a summary of the page, and only the JSON has everything."""

    @property
    def page(self) -> int:
        """Number of the page, starting at 1."""

    @property
    def text(self) -> str:
        """The diagram."""

    @property
    def nodes_left_out(self) -> int:
        """Number of nodes that are not in the diagram, because no edge in it leads to them."""

    @property
    def edges_left_out(self) -> int:
        """Number of edges that are not in the diagram, mostly because one of their ends is unresolved."""

# The classes below only describe what `Graph.to_dict` returns. They do not exist at runtime, so import
# them under `TYPE_CHECKING`.

class GraphDict(TypedDict):
    format_version: str
    source: SourceDict
    pages: list[PageDict]
    warnings: list[WarningDict]

class SourceDict(TypedDict):
    file: str | None
    unit: Literal['emu']

class WarningDict(TypedDict):
    code: str
    message: str
    part: str | None

class PageDict(TypedDict):
    kind: Literal['slide']
    index: int
    hidden: bool
    title: str | None
    notes: NotRequired[str]
    nodes: list[NodeDict]
    edges: list[EdgeDict]
    warnings: list[WarningDict]

class NodeDict(TypedDict):
    id: str
    kind: Literal['shape', 'picture', 'table', 'chart', 'smartart', 'group', 'divider']
    geometry: str | None
    text: str
    struck: NotRequired[list[list[int]]]
    parent: str | None
    bbox: list[int]
    rotation: NotRequired[float]
    label: NotRequired[LabelDict]
    rows: NotRequired[list[list[CellDict]]]
    image_hash: NotRequired[str]
    chart: NotRequired[ChartDict]

class LabelDict(TypedDict):
    text: str
    node: str
    via: Literal['overlap', 'nearby', 'own']

class CellDict(TypedDict):
    text: str
    struck: NotRequired[list[list[int]]]
    row_span: NotRequired[int]
    col_span: NotRequired[int]

# A list is a nested category, from the outer level to the inner one.
CategoryValue: TypeAlias = float | str | list[str | None] | None

class ChartDict(TypedDict):
    title: NotRequired[str]
    categories: NotRequired[list[CategoryValue]]
    category_format: NotRequired[str]
    series: list[SeriesDict]

class SeriesDict(TypedDict):
    type: Literal['column', 'bar', 'line', 'area', 'pie', 'doughnut', 'scatter', 'bubble', 'radar', 'stock', 'surface']
    name: NotRequired[str]
    categories: NotRequired[list[CategoryValue]]
    category_format: NotRequired[str]
    x: NotRequired[list[CategoryValue]]
    x_format: NotRequired[str]
    values: list[float | None]
    format: NotRequired[str]
    sizes: NotRequired[list[float | None]]

class EndDict(TypedDict):
    node: str | None
    via: Literal['attached', 'snapped', 'unresolved']
    point: list[int]
    candidates: NotRequired[list[str]]

EdgeDict = TypedDict(
    'EdgeDict',
    {
        'id': str,
        'kind': Literal['connects', 'points_at'],
        'origin': Literal['connector', 'line_shape', 'block_arrow', 'callout', 'smartart'],
        'arrow': Literal['none', 'forward', 'backward', 'both'],
        'label': LabelDict | None,
        'from': EndDict,
        'to': EndDict,
    },
)
