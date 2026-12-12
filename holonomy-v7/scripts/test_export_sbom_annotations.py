import base64
import gzip
import tempfile
import unittest
from pathlib import Path

from export_sbom_annotations import BATCH_SIZE, CHUNK_SIZE, encoded_chunks, format_batch


class ExportSbomAnnotationsTests(unittest.TestCase):
    def test_round_trips_compressed_inventory_chunks(self):
        payload = b'{"spdxVersion":"SPDX-2.3","packages":[]}' * 100
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "sbom.json"
            path.write_bytes(payload)
            encoded = "".join(encoded_chunks(path))
        decoded = gzip.decompress(base64.b64decode(encoded))
        self.assertEqual(decoded, payload)

    def test_chunks_are_bounded_and_numbered_across_batches(self):
        chunks = ["a" * CHUNK_SIZE for _ in range(BATCH_SIZE + 1)]
        first = format_batch(chunks, 0)
        second = format_batch(chunks, 1)
        self.assertEqual(len(first), BATCH_SIZE)
        self.assertEqual(len(second), 1)
        self.assertIn("title=cargo-sbom-01::1/7:", first[0])
        self.assertIn("title=cargo-sbom-07::7/7:", second[0])
        self.assertTrue(all(len(line.rsplit(":", 1)[1]) <= CHUNK_SIZE for line in first + second))

    def test_empty_batch_is_empty(self):
        self.assertEqual(format_batch(["only"], 1), [])


if __name__ == "__main__":
    unittest.main()
