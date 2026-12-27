import io
import zipfile

import pytest


@pytest.fixture
def damaged_deck() -> bytes:
    """A presentation whose only slide is missing."""
    relationship = '<Relationships><Relationship Id="r1" Type="/{}" Target="{}"/></Relationships>'
    parts = {
        '_rels/.rels': relationship.format('officeDocument', 'ppt/p.xml'),
        'ppt/p.xml': '<p:presentation><p:sldIdLst><p:sldId r:id="r1"/></p:sldIdLst></p:presentation>',
        'ppt/_rels/p.xml.rels': relationship.format('slide', 'slides/none.xml'),
    }
    data = io.BytesIO()
    with zipfile.ZipFile(data, 'w') as file:
        for name, content in parts.items():
            file.writestr(name, content)
    return data.getvalue()
