"""Nothing else notices when the hand-written stubs no longer fit the binding."""

from __future__ import annotations

import inspect
import sys
import typing
from pathlib import Path
from types import ModuleType, NoneType, UnionType
from typing import TYPE_CHECKING

import pytest

import pawffice
from pawffice import _core

if TYPE_CHECKING:
    from collections.abc import Iterator

PACKAGE = Path(pawffice.__file__).parent
DECK = Path(__file__).parents[2] / 'tests/fixtures/411_GIF説明資料.pptx'


@pytest.fixture(scope='module')
def stubs() -> Iterator[ModuleType]:
    path = PACKAGE / '_core.pyi'
    module = ModuleType('stubs')
    # Stubs may use a class before it is defined, which only works when annotations stay text.
    code = compile(path.read_text(encoding='utf-8'), path, 'exec', flags=annotations.compiler_flag)
    with pytest.MonkeyPatch.context() as patch:
        patch.setitem(sys.modules, 'stubs', module)
        exec(code, vars(module))
        yield module


def check(value: object, expected: object, path: str) -> None:
    """Fails unless `value` fits the type `expected` from the stubs."""
    origin, args = typing.get_origin(expected), typing.get_args(expected)
    if typing.is_typeddict(expected):
        assert isinstance(value, dict), path
        fields = typing.get_type_hints(expected, include_extras=True)
        required = {key for key, field in fields.items() if typing.get_origin(field) is not typing.NotRequired}
        assert required <= value.keys() <= fields.keys(), path
        for key, item in value.items():
            check(item, fields[key], f'{path}.{key}')
    elif origin is typing.NotRequired:
        check(value, args[0], path)
    elif origin in {typing.Union, UnionType}:
        options = [arg for arg in args if (arg is NoneType) == (value is None)]
        assert len(options) == 1, f'{path}: {value!r}'
        check(value, options[0], path)
    elif origin is typing.Literal:
        assert value in args, f'{path}: {value!r}'
    elif origin is list:
        assert isinstance(value, list), path
        for index, item in enumerate(value):
            check(item, args[0], f'{path}[{index}]')
    else:
        assert type(value) is expected, f'{path}: {value!r}'


def test_dicts_have_the_shape_in_the_stubs(stubs: ModuleType, damaged_deck: bytes) -> None:
    check(pawffice.read(DECK).to_dict(), stubs.GraphDict, 'graph')
    check(pawffice.read_bytes(damaged_deck).to_dict(), stubs.GraphDict, 'graph')


def public(thing: object) -> dict[str, object]:
    return {name: item for name, item in vars(thing).items() if not name.startswith('_')}


def test_stubs_and_binding_have_the_same_names_and_docstrings(stubs: ModuleType) -> None:
    for name in set(pawffice.__all__) - {'__version__'}:
        real, stub = getattr(_core, name), getattr(stubs, name)
        assert getattr(pawffice, name) is real
        assert inspect.getdoc(real), name
        assert inspect.getdoc(real) == inspect.getdoc(stub), name
        if not inspect.isclass(real):
            assert list(inspect.signature(real).parameters) == list(inspect.signature(stub).parameters)
            continue
        members, documented = public(real), public(stub)
        assert members.keys() == documented.keys(), name
        for member, item in members.items():
            assert inspect.getdoc(item) == inspect.getdoc(documented[member]), f'{name}.{member}'
    assert {name for name in public(_core) if name != '_core'} == set(pawffice.__all__) - {'__version__'}
