"""prep.py RUN COND dev|heldout|all [--per 6]  -> parts/COND/<qid>.NN, batches/RUN/bNN.txt"""
import json, sys, pathlib
run, cond, which = sys.argv[1:4]; per=int(sys.argv[4]) if len(sys.argv)>4 else 6
split=json.load(open('split.json'))
ids = split['dev']+split['heldout'] if which=='all' else split[which]
if len(sys.argv)>5: ids=[q for q in ids if q in set(sys.argv[5].split(','))]
pd=pathlib.Path('parts')/cond; pd.mkdir(parents=True, exist_ok=True)
for q in ids:
    t=pathlib.Path(f'prompts/{cond}/{q}.txt').read_text()
    n=0
    for i in range(0,len(t),18000):
        n+=1; (pd/f'{q}.{n:02d}').write_text(t[i:i+18000])
bd=pathlib.Path('batches')/run; bd.mkdir(parents=True, exist_ok=True)
pathlib.Path('answers')/run and (pathlib.Path('answers')/run).mkdir(parents=True, exist_ok=True)
for b in range(0,len(ids),per):
    (bd/f'b{b//per:02d}.txt').write_text('\n'.join(ids[b:b+per])+'\n')
print(run, cond, len(ids), 'batches', (len(ids)+per-1)//per)
