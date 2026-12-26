from importlib.metadata import version

import pawffice


def test_version_matches_installed_package_metadata() -> None:
    assert pawffice.__version__ == version('pawffice')
