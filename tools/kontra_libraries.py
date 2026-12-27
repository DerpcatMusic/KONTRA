"""The library corpus: set KONTRA_LIBRARIES to a directory containing Kontakt/ and UVI/.
Shell tools source kontra_libraries.sh, which reads the same environment variable."""
import os
from pathlib import Path

LIBRARIES = Path(os.environ.get("KONTRA_LIBRARIES", "/nonexistent/Libraries"))
KONTAKT = LIBRARIES / "Kontakt"
UVI = LIBRARIES / "UVI"
