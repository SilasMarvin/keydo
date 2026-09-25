import re, sys, json
SECTIONS = {
 'insert-index':'insert','normal-index':'normal','objects':'objects','CTRL-W':'ctrl-w',
 '[':'brackets','g':'g','z':'z','operator-pending-index':'op-pending','visual-index':'visual',
 'ex-edit-index':'cmdline','terminal-mode-index':'terminal',':index':'ex',
}
def parse(path):
    out=[]; sec=None; cur=None
    for raw in open(path, encoding='utf-8'):
        line = raw.rstrip('\n').expandtabs(8)
        m = re.match(r'^\d(\.\d)?\.? .*?\*([^*]+)\*', line)
        if m and line.lstrip()[0].isdigit():
            tags = re.findall(r'\*([^*]+)\*', line)
            for t in tags:
                if t in SECTIONS: sec = SECTIONS[t]
            cur=None; continue
        if sec in (None,'cmdline','terminal','ex'): 
            if sec in ('cmdline','terminal','ex'): pass
            else: continue
        if sec == 'insert' and line.startswith('commands in CTRL-X submode'): sec='insert-ctrl-x'; cur=None; continue
        if sec == 'insert-ctrl-x' and line.startswith('commands in completion mode'): sec='insert-completion'; cur=None; continue
        m = re.match(r'^\|([^|]+)\|\s+(.*)$', line)
        if m:
            tag, rest = m.group(1), m.group(2)
            parts = re.split(r'\s{2,}', rest.strip())
            cmd = parts[0]; note=''; desc_parts = parts[1:]
            if desc_parts and re.fullmatch(r'\d(,\d)?', desc_parts[0]):
                note = desc_parts[0]; desc_parts = desc_parts[1:]
            cur = dict(section=sec, tag=tag, keys=cmd, note=note, desc=' '.join(desc_parts))
            out.append(cur); continue
        m2 = re.match(r'^ {16}(\S.*)$', line)
        if sec and m2:
            parts = re.split(r'\s{2,}', m2.group(1).strip())
            cmd=parts[0]; rest=parts[1:]; note=''
            if rest and re.fullmatch(r'\d(,\d)?', rest[0]): note=rest[0]; rest=rest[1:]
            cur = dict(section=sec, tag='', keys=cmd, note=note, desc=' '.join(rest))
            out.append(cur); continue
        m3 = re.match(r'^\*([^*]+)\*\s+(\S+)\s+(.*)$', line)
        if sec and m3 and m3.group(1).startswith('<'):
            cur = dict(section=sec, tag=m3.group(1), keys=m3.group(2), note='', desc=m3.group(3).strip())
            out.append(cur); continue
        if cur and re.match(r'^\s{8,}\S', line) and not line.strip().startswith('|'):
            s=line.strip()
            if re.fullmatch(r'\d(,\d)?', s.split('  ')[0]) and not cur['note']:
                cur['note']=s.split()[0]; s=s[len(cur['note']):].strip()
            cur['desc'] = (cur['desc']+' '+s).strip(); continue
        if not line.strip() or line.startswith('==='): cur=None
    for e in out:
        # Rows whose key and description are separated by a single space.
        for k in ('CTRL-\\ CTRL-N', 'CTRL-\\ CTRL-G', 'CTRL-V {number}', 'CTRL-R CTRL-R {regname}'):
            if e['keys'].startswith(k + ' ') and not e['desc']:
                e['desc'] = e['keys'][len(k) + 1:]; e['keys'] = k
        if e['keys'].startswith('CTRL-V {number} '):
            e['desc'] = e['keys'][len('CTRL-V {number} '):] + ' ' + e['desc']; e['keys'] = 'CTRL-V {number}'
        if e['keys'].endswith(' 2') and e['keys'].startswith(('[<', ']<')):
            e['keys'] = e['keys'][:-2]; e['note'] = '2'
    return out
if __name__=='__main__':
    print(json.dumps(parse(sys.argv[1]), indent=1))
