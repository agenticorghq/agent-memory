"""pool.py NAME RUN... : anonymise judge files of runs into gpool/NAME/<token>.txt, lists of 30, map.json"""
import json, sys, pathlib, random, secrets
name, runs = sys.argv[1], sys.argv[2:]
pd=pathlib.Path('gpool')/name; pd.mkdir(parents=True, exist_ok=True)
items=[(r,p.stem) for r in runs for p in sorted(pathlib.Path('judge',r).glob('*.txt'))]
random.shuffle(items); m={}
for r,q in items:
    t=secrets.token_hex(4); m[t]=[r,q]
    pd.joinpath(t+'.txt').write_text(pathlib.Path('judge',r,q+'.txt').read_text())
toks=list(m)
for b in range(0,len(toks),30): pd.joinpath(f'g{b//30:02d}.lst').write_text('\n'.join(toks[b:b+30])+'\n')
pathlib.Path('gmaps').mkdir(exist_ok=True); json.dump(m,open(f'gmaps/{name}.json','w'))
print(name,len(m),'lists',(len(m)+29)//30)
