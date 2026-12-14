import json, sys, pathlib, re
PREFIX='I will give you several history chats between you and a user. Please answer the question based on the relevant chat history. Answer the question step by step: first extract all the relevant information, and then reason over the information to get the answer.\n\n\nHistory Chats:\n\n'
cond, tmpl = sys.argv[1], sys.argv[2]
split=json.load(open('split.json')); ids=set(split['dev'])|set(split['heldout'])
out=pathlib.Path('prompts')/cond; out.mkdir(parents=True, exist_ok=True)
t=open(tmpl).read() if tmpl!='-' else None
for l in open('/mnt/project-files/scratch/round47/d12k_p1.jsonl'):
    r=json.loads(l)
    if r['question_id'] not in ids: continue
    p=r['prompt']
    if t:
        assert p.startswith(PREFIX)
        m=re.search(r'\n\nCurrent Date: (.*)\nQuestion: (.*)\nAnswer \(step by step\):$', p, re.S)
        hist=p[len(PREFIX):m.start()]
        p=t.replace('{history}',hist).replace('{date}',m.group(1)).replace('{question}',m.group(2)).rstrip('\n')
    (out/f"{r['question_id']}.txt").write_text(p)
print(len(list(out.iterdir())))
