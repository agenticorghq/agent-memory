"""score.py POOL... -> labels/<run>.json and summary"""
import json, sys, pathlib, collections
gold=json.load(open('gold.json')); split=json.load(open('split.json'))
pathlib.Path('labels').mkdir(exist_ok=True)
for pool in sys.argv[1:]:
    m=json.load(open(f'gmaps/{pool}.json')); lab=collections.defaultdict(dict)
    for f in pathlib.Path('gpool',pool).glob('g*.out'):
        for l in f.read_text().split('\n'):
            p=l.split()
            if len(p)>=2 and p[0] in m:
                r,q=m[p[0]]; lab[r][q]='yes' in p[1].lower()
    missing=[t for t in m if m[t][1] not in lab[m[t][0]]]
    print(pool,'ungraded',len(missing),missing[:5])
    for r,d in lab.items():
        old=json.load(open(f'labels/{r}.json')) if pathlib.Path(f'labels/{r}.json').exists() else {}
        old.update(d); json.dump(old,open(f'labels/{r}.json','w'),indent=0)
for f in sorted(pathlib.Path('labels').glob('*.json')):
    d=json.load(open(f))
    for h in ['dev','heldout']:
        ids=[q for q in split[h] if q in d]
        if ids: print(f.stem,h,f'{sum(d[q] for q in ids)}/{len(ids)}')
