import errno
import json
from pathlib import Path

import pytest

import pawffice

ROOT = Path(__file__).parents[2]
DECK = ROOT / 'tests/fixtures/411_GIF説明資料.pptx'
SLIDES = [8, 11, 45]


@pytest.fixture(scope='module')
def graph() -> pawffice.Graph:
    return pawffice.read(DECK, pages=SLIDES)


def test_read_accepts_a_path_as_an_object_or_text() -> None:
    from_object = pawffice.read(DECK, pages=[11]).to_dict()
    assert from_object['source']['file'] == DECK.name
    assert pawffice.read(str(DECK), pages=[11]).to_dict() == from_object


def test_read_returns_every_page_by_default() -> None:
    assert [page['index'] for page in pawffice.read(DECK).to_dict()['pages']] == list(range(1, 53))


def test_read_bytes_has_no_file_name() -> None:
    from_path = pawffice.read(DECK, pages=[11]).to_dict()
    from_bytes = pawffice.read_bytes(DECK.read_bytes(), pages=[11]).to_dict()
    assert from_bytes['source']['file'] is None
    assert from_bytes['pages'] == from_path['pages']


def test_pages_come_in_the_order_of_the_file() -> None:
    pages = pawffice.read(DECK, pages=(11, 8, 11)).to_dict()['pages']
    assert [page['index'] for page in pages] == [8, 11]
    assert pawffice.read(DECK, pages=[]).to_dict()['pages'] == []


@pytest.mark.parametrize('page', [0, 53, -1, 2**64])
def test_a_page_outside_the_file_is_an_index_error(page: int) -> None:
    with pytest.raises(IndexError, match='page'):
        pawffice.read(DECK, pages=[8, page])
    with pytest.raises(IndexError, match='page'):
        pawffice.read_bytes(DECK.read_bytes(), pages=[page])


@pytest.mark.parametrize('pages', [8, '8', ['8'], [8.0]])
def test_pages_must_be_whole_numbers(pages: object) -> None:
    with pytest.raises(TypeError):
        pawffice.read(DECK, pages=pages)  # pyrefly: ignore[bad-argument-type]


def test_pages_can_only_be_given_by_name() -> None:
    with pytest.raises(TypeError):
        pawffice.read(DECK, [8])  # pyrefly: ignore[bad-argument-count]


def test_to_json_is_the_same_text_as_in_rust(graph: pawffice.Graph) -> None:
    snapshot = ROOT / 'crates/pawffice_pptx/tests/snapshots/sample_deck__slides.snap.json'
    assert graph.to_json().encode() == snapshot.read_bytes()


def test_to_dict_agrees_with_the_json(graph: pawffice.Graph) -> None:
    assert graph.to_dict() == json.loads(graph.to_json())


def test_to_mermaid_returns_one_diagram_for_each_page(graph: pawffice.Graph) -> None:
    diagrams = graph.to_mermaid()
    assert [diagram.page for diagram in diagrams] == SLIDES
    assert all(diagram.text.startswith('flowchart LR\n') for diagram in diagrams)
    assert 's8_35 --> s8_36' in diagrams[0].text
    left_out = [(diagram.nodes_left_out, diagram.edges_left_out) for diagram in diagrams]
    assert left_out == [(19, 0), (15, 2), (62, 0)]


def test_warnings_of_the_file(graph: pawffice.Graph, damaged_deck: bytes) -> None:
    assert graph.warnings == []
    graph = pawffice.read_bytes(damaged_deck)
    [warning] = graph.warnings
    assert (warning.code, warning.part) == ('part_missing', 'ppt/slides/none.xml')
    assert 'slide 1' in warning.message
    assert graph.to_dict()['warnings'] == [
        {'code': warning.code, 'message': warning.message, 'part': warning.part},
    ]
    assert repr(warning) == f"GraphWarning(code='part_missing', message='{warning.message}', part='{warning.part}')"


def test_a_missing_file_is_a_normal_file_not_found_error(tmp_path: Path) -> None:
    path = tmp_path / 'ない.pptx'
    with pytest.raises(FileNotFoundError, match='ない') as raised:
        pawffice.read(path)
    assert raised.value.errno == errno.ENOENT
    assert raised.value.filename == path


@pytest.mark.parametrize('data', [b'', b'not a presentation', DECK.read_bytes()[:10_000]])
def test_an_unusable_file_is_an_office_error(data: bytes, tmp_path: Path) -> None:
    with pytest.raises(pawffice.OfficeError) as raised:
        pawffice.read_bytes(data)
    assert type(raised.value) is pawffice.OfficeError
    assert str(raised.value)
    path = tmp_path / 'a.pptx'
    path.write_bytes(data)
    with pytest.raises(pawffice.OfficeError):
        pawffice.read(path)


def test_a_password_protected_file_is_an_encrypted_error() -> None:
    data = bytes.fromhex('d0cf11e0a1b11ae1') + 'EncryptedPackage'.encode('utf-16-le')
    with pytest.raises(pawffice.EncryptedError, match='password'):
        pawffice.read_bytes(data)
    assert issubclass(pawffice.EncryptedError, pawffice.OfficeError)
