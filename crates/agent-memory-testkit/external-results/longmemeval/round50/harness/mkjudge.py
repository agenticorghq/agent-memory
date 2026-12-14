"""mkjudge.py RUN [RUN...] -> judge/RUN/<qid>.txt and judge/RUN/gNN.txt lists of 30"""
import json, sys, pathlib
sys.path.insert(0,'/home/user/agent-memory/spikes/lme-baseline/py')
from templates import judge_prompt
gold=json.load(open('gold.json'))
for run in sys.argv[1:]:
    jd=pathlib.Path('judge')/run; jd.mkdir(parents=True, exist_ok=True)
    ids=sorted(p.stem for p in pathlib.Path('answers',run).glob('*.txt'))
    for q in ids:
        g=gold[q]; resp=pathlib.Path('answers',run,q+'.txt').read_text().strip()
        jd.joinpath(q+'.txt').write_text(judge_prompt(g['type'],g['question'],g['answer'],resp,'_abs' in q))
    for b in range(0,len(ids),30):
        jd.joinpath(f'g{b//30:02d}.lst').write_text('\n'.join(ids[b:b+30])+'\n')
    print(run,len(ids))
