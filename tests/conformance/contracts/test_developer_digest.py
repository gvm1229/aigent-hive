"""Managed developer digest formatting. No installation or app control."""
import hashlib
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]


@unittest.skipUnless(os.name == 'nt', 'Windows native paths and PowerShell')
class DeveloperDigest(unittest.TestCase):
    def test_native_windows_path_digest_has_no_filename_escape_prefix(self):
        script = (ROOT / 'scripts/dev-install.sh').read_text(encoding='utf-8')
        function = re.search(r'(?ms)^sha256_file\(\) \{.*?^\}', script).group()
        with tempfile.TemporaryDirectory(prefix='hive digest ') as temporary:
            file = Path(temporary) / 'file with spaces'
            file.write_bytes(b'unchanged executable fixture')
            result = subprocess.run(['C:/Program Files/Git/bin/bash.exe', '--noprofile', '--norc', '-s', '--', str(file)],
                                    input=(function+'\nsha256_file "$1"\n').encode(), capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr.decode(errors='replace'))
        self.assertEqual(result.stdout.decode().strip(), hashlib.sha256(b'unchanged executable fixture').hexdigest())

    def test_managed_rollback_accepts_an_exact_legacy_digest_without_editing_it(self):
        with tempfile.TemporaryDirectory(prefix='hive digest rollback ') as temporary:
            folder = Path(temporary)
            target = folder / 'fake hive.exe'
            target.write_bytes(b'developer fixture')
            state = folder / 'state'
            state.mkdir()
            (state / 'target-path').write_text(str(target)+'\n', encoding='utf-8')
            (state / 'original').write_bytes(b'original fixture')
            (state / 'developer-sha256').write_text('\\'+hashlib.sha256(target.read_bytes()).hexdigest()+'\n', encoding='utf-8')
            native = state.as_posix()
            unix = '/'+native[0].lower()+native[2:]
            result = subprocess.run(['C:/Program Files/Git/bin/bash.exe', '--noprofile', '--norc',
                                     str(ROOT / 'scripts/dev-install.sh'), '--rollback', '--state-dir', unix],
                                    capture_output=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stderr.decode(errors='replace'))
            self.assertEqual(target.read_bytes(), b'original fixture')
            self.assertFalse(state.exists())


if __name__ == '__main__':
    unittest.main()
