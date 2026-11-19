import contextlib
import io
import json
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import numpy as np

import public_data
from outcomes import evaluate


class PublicDataTests(unittest.TestCase):
    def test_only_initial_request_and_observed_results_survive(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            archive = root / "sample.tar.gz"
            (root / "source.json").write_text('{}')
            with tarfile.open(archive, 'w:gz') as out:
                for model, score in [('a',1),('b',0)]:
                    records = [{"origin_query":"Write a function", "score":score, "cost":0,
                                "prediction":"SECRET_OUTPUT", "ground_truth":"SECRET_GOLD", "prompt":"SECRET_TEST"},
                               {"origin_query":"Use PowerShell on Windows", "score":1},
                               {"origin_query":"unknown result", "score":None}]
                    content = json.dumps({"records":records}).encode()
                    info = tarfile.TarInfo(f'bench-release/mbpp/test/{model}/result.json')
                    info.size = len(content)
                    out.addfile(info,io.BytesIO(content))
            with patch.object(public_data, 'DATA', root), patch.object(public_data, 'HERE', root):
                with contextlib.redirect_stdout(io.StringIO()):
                    public_data.collect(archive)
            text = (root / 'outcomes.jsonl').read_text()
            self.assertNotIn('SECRET', text)
            rows = [json.loads(line) for line in text.splitlines()]
            self.assertEqual(len(rows),1)
            self.assertEqual(set(rows[0]['outcomes']), {'a','b'})
            self.assertEqual(rows[0]['outcomes']['a']['successes'],1)
            self.assertEqual(rows[0]['outcomes']['b']['successes'],0)
            self.assertEqual(rows[0]['outcomes']['a']['costs'],[])
            report = json.loads((root/'result-public-data.json').read_text())
            self.assertEqual(report['excluded'], {'windows':2,'invalid':2})

    def test_windows_filter_preserves_platform_neutral_window_algorithms(self):
        for text in ['PowerShell script','run on windows','Windows 11 file API','win32 API','cmd.exe']:
            self.assertIsNotNone(public_data.WINDOWS.search(text))
        for text in ['sliding windows over a list','Python function','日本語の文字列を処理']:
            self.assertIsNone(public_data.WINDOWS.search(text))

    def test_missing_outcomes_are_not_counted_as_failures_and_zero_cost_is_unknown(self):
        predictions = np.array([[.9,.8],[.2,.8]])
        target = np.array([[1.,0.],[0.,1.]])
        mask = np.array([[True,False],[True,True]])
        rows = [{'outcomes':{'a':{'costs':[]}}},{'outcomes':{'a':{'costs':[]},'b':{'costs':[.2]}}}]
        result = evaluate(predictions,target,mask,np.array([0,1]),0,np.array([0.,.2]),rows,['a','b'])
        self.assertEqual(result['complete_queries'],1)
        self.assertEqual(result['routed_success_complete'],1.)
        self.assertEqual(result['fixed_success_complete'],0.)
        self.assertEqual(result['recorded_cost']['fixed'], {'coverage':0,'mean':None})


if __name__ == '__main__':
    unittest.main()
