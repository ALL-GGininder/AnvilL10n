import subprocess
import sys

import pytest

from anvill10n import __version__
from anvill10n.cli import main


def test_module_entry_point():
    result = subprocess.run(
        [sys.executable, "-m", "anvill10n", "--version"], capture_output=True, text=True
    )
    assert result.returncode == 0
    assert result.stdout.strip() == f"anvill10n {__version__}"


def test_unknown_argument_is_rejected():
    with pytest.raises(SystemExit) as error:
        main(["--no-such-option"])
    assert error.value.code == 2
