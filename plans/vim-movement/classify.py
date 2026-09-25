import json
CORPUS = '../../plugins/keydo_vim_movement/parity/'
lines=open(CORPUS + 'fixture.txt').read().split('\n')
def off(l,c): return sum(len(x)+1 for x in lines[:l-1])+c
text='\n'.join(lines)
specs={s['id']:s for s in json.load(open(CORPUS + 'specs.json'))}
res=json.load(open(CORPUS + 'results.json'))['results']
for r in res:
    s=specs[r['id']]; S=tuple(s['start']); E=tuple(r['end'])
    r['start']=list(S)
    if r.get('op')=='rejected': kind='op-rejected'
    elif 'regtype' not in r: kind='-'
    elif r['regtype']!='charwise': kind=r['regtype']
    else:
        a,b=sorted([off(*S),off(*E)]); d=r['deleted']
        kind = 'exclusive' if d==text[a:b] and a!=b else 'inclusive' if d==text[a:b+1] else 'charwise*'
        # :h exclusive-linewise rule 1: an exclusive motion ending in column 0 moves its end to the
        # end of the previous line and becomes inclusive.
        if kind=='charwise*' and E[1]==0 and d==text[a:b-1]: kind='exclusive (rule 1)'
        # Operator-pending lets the end sit one past the last char (`dl`/`dw` at end of line/buffer).
        if kind=='inclusive' and S==E: kind='exclusive (past end)'
        if kind=='charwise*' and d==text[a:b+1] and b+1<=len(text): pass
    if s['keys'].startswith('v') and 'op_keys' in s: kind = r.get('regtype','op-rejected')
    if s.get('op') in ('c','y') or s.get('no_motion'): kind = r.get('regtype','op-rejected')
    r['kind']=kind
json.dump(res,open('classified.json','w'),indent=1)
if __name__=='__main__':
    for r in res:
        S=tuple(r['start']); E=tuple(r['end'])
        vis = f"vis={r['visual'][0]}:{r['visual'][1]}-{E[0]}:{E[1]} {r['visual_mode']}" if r.get('visual') else ''
        d = repr(r.get('deleted',''))[:48] if r['kind'] in ('charwise*','charwise','linewise') or r['id'][0] in 'ai2' or '-' in r['id'] else ''
        print(f"{r['id']:<18} {r['keys']!r:<20} {S[0]}:{S[1]:<3}-> {'stay' if S==E else f'{E[0]}:{E[1]}':<7} jump={str(r.get('jump','?'))[0]} scr={str(r['scrolled'])[0]} {r['kind']:<12} {vis} {d}")
