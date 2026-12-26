"""
Reference model of the Handy v3 MedASR text pipeline (medical_dictation.rs + actions.rs marker handling).
Pure Python port written for testing WITHOUT a Rust compiler. It mirrors the Rust logic; it is not the
shipped code. Use it as an oracle: run `python medical_pipeline_reference.py`.

Group 1 = key assertions copied from the Rust unit tests (must pass).
Group 2 = residual defects R1-R4 and the initial-heading regression from Handy_v3_Test_Report.md.
All groups must pass after the current source patch. This is a Python reference simulation, not a Rust test.
"""
# Faithful Python port of handy v3 medical_dictation.rs + actions.rs marker normalisation (pure logic only)
import re
from pathlib import Path
L = r"[^\W\d_]"   # \p{L}
RULES = [("{full stop}","."),("{fullstop}","."),("{period}","."),("{comma}",","),("{colon}",":"),("{semicolon}",";"),
("{semi colon}",";"),("{exclamation mark}","!"),("{exclamation point}","!"),("{open bracket}","("),("{close bracket}",")"),
("{open parenthesis}","("),("{close parenthesis}",")"),("{open paren}","("),("{close paren}",")"),("{left bracket}","("),
("{right bracket}",")"),("{back bracket}",")"),("{bracket close}",")"),("{bracket closed}",")"),("{bracket closeed}",")"),
("{closing bracket}",")"),("{end bracket}",")"),("{open square bracket}","["),("{close square bracket}","]"),
("{dash}","-"),("{hyphen}","-"),("{slash}","/"),("{question mark}","?"),("{query}","?"),
("{new line}",r"\n"),("{newline}",r"\n"),("{next line}",r"\n"),("{new paragraph}",r"\n\n"),("{next paragraph}",r"\n\n"),
("[Clinical Profile]",r"\nClinical Profile\n"),("[Technique]",r"\nTechnique\n"),("[Findings]",r"\nFindings\n"),
("[Impression]",r"\nImpression\n"),("[History]",r"\nHistory\n"),("[Report]",r"\nReport\n")]
PHRASES = [("retromulolar trigone","retromolar trigone"),("trigon","trigone"),("cox","Koch's"),("cocks","Koch's"),
("BI-RADS category TIV","LI-RADS LR-TIV"),("C CT","CECT"),("onehour","1 hour"),("HUvue","HU value"),("HUvalue","HU value"),
("hem-icircumferential","hemicircumferential"),("hypperdense","hyperdense"),("excredted","excreted"),
("ulcerroproliferative","ulceroproliferative"),("lcerroproliferative","ulceroproliferative"),("ulcer ofproliferative","ulceroproliferative")]

def canon(marker):
    m=marker.strip()
    if not m: return None
    pair=(m[0],m[-1])
    if pair not in (("{","}"),("[","]")): return None
    body=" ".join(m[1:-1].split()).lower()
    return None if not body else m[0]+body+m[-1]

def norm_markers(inp, rules, preserve):
    rep={}
    for mk,r in rules:
        k=canon(mk)
        if k: rep[k]=r.replace(r"\n","\n").replace(r"\t","\t")
    out=[];i=0;ch=list(inp)
    while i<len(ch):
        op=ch[i]; cl={"{":"}","[":"]"}.get(op)
        if cl and cl in ch[i+1:]:
            end=i+1+ch[i+1:].index(cl); marker="".join(ch[i:end+1]); key=canon(marker)
            if key and key in rep:
                out.append(rep[key]); i=end+1
                if op=="[":
                    c=i
                    while c<len(ch) and ch[c].isspace() and ch[c]!="\n": c+=1
                    if c<len(ch) and ch[c]==":": i=c+1
                continue
        out.append(op); i+=1
    s="".join(out)
    s=re.sub(r"[ \t]+([.,:;?!])",r"\1",s); s=re.sub(r"([\[(])[ \t]+",r"\1",s); s=re.sub(r"[ \t]+([\])])",r"\1",s)
    s=s.replace("\r\n","\n").replace("\r","\n")
    if preserve: return "\n".join(l.strip(" \t") for l in s.split("\n"))
    return "\n".join(l.strip() for l in s.split("\n")).strip()

def strip_period(inp):
    t=inp.rstrip()
    if t.endswith("{full stop}") or t.endswith("{fullstop}") or t.endswith("{period}"): return inp
    if t.endswith("..") and not t.endswith("..."):
        i=len(t)-1
        return inp[:i]+inp[i+1:]
    if not t.endswith(".") or t.endswith("..."): return inp
    i=len(t)-1
    return inp[:i]+inp[i+1:]

def isw(c): return c.isalnum() or c=="_"
def preserve_cap(matched, repl):
    sf=next((c for c in matched if c.isalpha()),None)
    idx=next((i for i,c in enumerate(repl) if c.isalpha()),None)
    if sf and sf.isupper() and idx is not None:
        return repl[:idx]+repl[idx].upper()+repl[idx+1:]
    return repl
def apply_phr(inp, rules):
    out=inp
    for find,repl in sorted([r for r in rules if r[0].strip()],key=lambda r:-len(r[0])):
        terms=r"\s+".join(re.escape(w) for w in find.split())
        rx=re.compile(terms,re.I); r2=repl.replace(r"\n","\n").replace(r"\t","\t")
        fs=isw(find[0]); fe=isw(find[-1]); res=[];cur=0
        for m in rx.finditer(out):
            lok=(not fs) or m.start()==0 or not isw(out[m.start()-1])
            rok=(not fe) or m.end()==len(out) or not isw(out[m.end()])
            if not(lok and rok): continue
            res.append(out[cur:m.start()]); res.append(preserve_cap(m.group(0),r2)); cur=m.end()
        if cur>0: res.append(out[cur:]); out="".join(res)
    return out

HEAD=re.compile(r"(?i)^\s*(technique|findings|clinical\s+profile|report|impression|history)\s*:?\s*$")
HN={"technique":"Technique:","findings":"Findings:","clinical profile":"Clinical Profile:","report":"Report:","impression":"Impression:","history":"History:"}
def norm_heads(inp):
    o=[]
    for line in inp.split("\n"):
        w=line.strip(" \t"); m=HEAD.match(w)
        if m:
            h=re.sub(r"\s+"," ",m.group(1).lower()); o.append(HN.get(h,w))
        else: o.append(line)
    return "\n".join(o)

SMALL="zero|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen"
DIG="one|two|three|four|five|six|seven|eight|nine"; TENS="twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety"
u100=f"(?:(?:{TENS})(?:[ -]+(?:{DIG}))?|(?:{SMALL}))"
u1000=f"(?:(?:{DIG})[ -]+hundred(?:[ -]+(?:and[ -]+)?{u100})?|{u100})"
INTE=f"(?:{u1000}[ -]+thousand(?:[ -]+(?:and[ -]+)?{u1000})?|{u1000})"
DEC=f"(?:{INTE})[ -]+point[ -]+(?:zero|{DIG})(?:[ -]+(?:zero|{DIG}))*"
NUMRE=re.compile(rf"(?i)\b(?:{DEC}|{INTE})\b")
NW={w:i for i,w in enumerate(SMALL.split("|"))}
NW.update({"twenty":20,"thirty":30,"forty":40,"fifty":50,"sixty":60,"seventy":70,"eighty":80,"ninety":90,"hundred":100,"thousand":1000})
def pu100(w):
    if not w or any(x in("and","hundred","thousand") for x in w): return None
    if len(w)==1:
        v=NW.get(w[0]); 
        return v if v is not None and v<=90 and (v<20 or v%10==0) else None
    if len(w)==2:
        t=NW.get(w[0]); u=NW.get(w[1])
        if t and u and 20<=t<=90 and t%10==0 and 1<=u<=9: return t+u
    return None
def pu1000(w):
    if not w: return None
    if len(w)>=2 and w[1]=="hundred":
        m=NW.get(w[0]); 
        if m is None or not 1<=m<=9: return None
        rem=w[2:]
        if rem and rem[0]=="and":
            rem=rem[1:]
            if not rem: return None
        tail=0 if not rem else pu100(rem)
        return None if tail is None else m*100+tail
    return pu100(w)
def pint(w):
    if not w: return None
    th=[i for i,x in enumerate(w) if x=="thousand"]
    if len(th)>1: return None
    if th:
        p=th[0]
        if p==0: return None
        left=pu1000(w[:p])
        if not left: return None
        rw=w[p+1:]
        if rw and rw[0]=="and":
            rw=rw[1:]
            if not rw: return None
        right=0 if not rw else pu1000(rw)
        return None if right is None else left*1000+right
    return pu1000(w)
def pphrase(ph):
    w=ph.lower().replace("-"," ").split()
    if not w: return None
    pts=[i for i,x in enumerate(w) if x=="point"]
    if pts:
        if len(pts)!=1: return None
        p=pts[0]
        if p==0 or p+1>=len(w): return None
        ip=pint(w[:p]); 
        if ip is None: return None
        ds=[]
        for x in w[p+1:]:
            v=NW.get(x)
            if v is None or v>=10: return None
            ds.append(str(v))
        return f"{ip}.{''.join(ds)}"
    r=pint(w); return None if r is None else str(r)
COMP=set(SMALL.split("|"))|set(TENS.split("|"))|{"hundred","thousand","point"}
ORDS="first|second|third|fourth|fifth|sixth|seventh|eighth|ninth|tenth|eleventh|twelfth"
def adj_before(b):
    t=b.rstrip(" \t\r\n-"); m=re.search(r"([^\W\d_]*)$",t); return (m.group(1) if m else "").lower() in COMP
def adj_after(a):
    t=a.lstrip(" \t\r\n-"); m=re.match(r"[^\W\d_]*",t); return m.group(0).lower() in COMP
UNIT=re.compile(r"(?i)^\s*(?:hours?|minutes?|seconds?|days?|weeks?|months?|years?|centimeters?|centimetres?|millimeters?|millimetres?|meters?|metres?|kilometers?|kilometres?|cm|mm|km|m|kilograms?|kg|grams?|g|milligrams?|mg|milliliters?|millilitres?|ml|litres?|liters?|degrees?|°|percent|percentage|times|fold|mmol|meq|hz|bpm)\b")
def few(after):
    s=after.lstrip(" \t")
    if s.startswith("\n") or s.startswith("\r"): return False
    w=s.split()
    return len(w)>=2 and w[0].lower()=="a" and w[1].lower()=="few"
def starts_few(after):
    s=after.lstrip(" \t")
    if s.startswith("\n") or s.startswith("\r"): return False
    w=s.split()
    return bool(w) and w[0].lower()=="few"
ROMAN={"one":"I","two":"II","three":"III","four":"IV","five":"V","six":"VI","seven":"VII","eight":"VIII","nine":"IX","ten":"X","eleven":"XI","twelve":"XII"}
RV={i+1:r for i,r in enumerate("I II III IV V VI VII VIII IX X XI XII".split())}
NUMTOK="(?:twelve|eleven|ten|nine|eight|seven|six|five|four|three|two|one|1[0-2]|[1-9])"
SUF=r"(?:[ \t]+(?-i:[ABC])\b)?"
CTX=re.compile(rf"(?i)\b(segment|segments|level|levels)[ \t]+({NUMTOK}{SUF}(?:(?:[ \t]*,[ \t]*|[ \t]+and[ \t]+|[ \t]+to[ \t]+|[ \t]*-[ \t]*){NUMTOK}{SUF})*)")
NT=re.compile(rf"(?i)\b({NUMTOK})(?:[ \t]+((?-i:[ABC]))\b)?")
def seglevel(inp):
    def f(m):
        # Regex has no look-ahead in Rust; manually reject partial tokens and decimals.
        tail = inp[m.end():]
        if tail and (tail[0].isalnum() or tail[0] == '_' or
                     (tail.startswith('.') and len(tail) > 1 and tail[1].isdigit())):
            return m.group(0)
        numbers_text=m.group(2)
        if few(tail) or (numbers_text.rstrip().endswith(" A") and starts_few(tail)): return m.group(0)
        def g(n):
            raw=n.group(1)
            rom=RV.get(int(raw),raw) if raw.isdigit() else ROMAN.get(raw.lower(),"")
            return rom+(n.group(2) or "").lower()
        return f"{m.group(1)} {NT.sub(g,m.group(2))}"
    return CTX.sub(f,inp)
def numbers(inp):
    out=seglevel(inp); src=out
    def og(m):
        b=src[:m.start()].rstrip()
        if b.endswith("-"):
            tb=src[:m.start()].rstrip(" \t\r\n-").split()
            if tb and tb[-1].lower() in NW: return m.group(0)
        return {"first":"1st","second":"2nd","third":"3rd","fourth":"4th","fifth":"5th","sixth":"6th","seventh":"7th","eighth":"8th","ninth":"9th","tenth":"10th","eleventh":"11th","twelfth":"12th"}[m.group(0).lower()]
    out=re.sub(rf"(?i)\b({ORDS})\b",og,src)
    ns=out
    def ng(m):
        found=m.group(0); b=ns[:m.start()]; a=ns[m.end():]
        if adj_before(b) or adj_after(a): return found
        ta=a.lstrip()
        if ta.startswith("-"):
            nxt=re.split(r"[^\W\d_]+|\W",ta.lstrip(" \t\r\n-"))  # placeholder
            first=re.match(r"[^\W\d_]*",ta.lstrip(" \t\r\n-")).group(0).lower()
            if first in ORDS.split("|"): return found
        bw=b.split()
        aw=a.split()
        clean_word = lambda w: re.sub(r"^[^A-Za-z0-9]+|[^A-Za-z0-9]+$", "", w).lower()
        if found.lower() == "one" and len(aw) >= 2 and aw[0].lower() in ("or", "to") and clean_word(aw[1]) in NW:
            return found
        if len(bw) >= 2 and bw[-2].lower() == "one" and bw[-1].lower() in ("or", "to") and clean_word(found) in NW:
            return found
        if bw and bw[-1].lower() in("the","these","those","both","either"): return found
        if bw and bw[-1].lower() in("level","levels","segment","segments") and few(a): return found
        n=pphrase(found)
        if n is None: return found
        if n=="1" and not UNIT.match(a): return found
        return n
    out=NUMRE.sub(ng,ns)
    out=re.sub(r"(?i)(\bHU\s+value\s+)plus\s+(\d+(?:\.\d+)?)",r"\1+\2",out)
    out=re.sub(r"(?i)(\bHU\s+value\s+)minus\s+(\d+(?:\.\d+)?)",r"\1-\2",out)
    return re.sub(r"(?i)\bT[ \t]+(one|two|1|2)\b", lambda m: "T1" if m.group(1).lower() in ("one", "1") else "T2", out)

def first_alpha(tok,up):
    if not tok or not tok[0].isalpha(): return tok
    return (tok[0].upper() if up else tok[0].lower())+tok[1:]
def decap(tok):
    if all((not c.isalpha()) or c.isupper() for c in tok): return False
    if tok.lower() in ("ct","mri","cns","cect","hu","kochs","li-rads","bi-rads","t1","t2"): return False
    for _,r in PHRASES:
        if tok in r.split() and any(c.isupper() for c in r): return False
    return tok[0].isupper()
def boundary(t):
    for c in reversed(t):
        if c not in " \t": return c in "\n.?!:"
    return False
class State:
    def __init__(s): s.cap=True; s.has_emitted_text=False
def capitalize(inp,state,rest_always=True):
    out=[];ch=list(inp);i=0;cap=state.cap;first=True
    while i<len(ch):
        c=ch[i]
        if c=="\n": out.append(c); cap=True; i+=1; continue
        if c.isalnum() or c=="'" or c=="-":
            s=i
            while i<len(ch) and (ch[i].isalnum() or ch[i] in "'-"): i+=1
            tok="".join(ch[s:i]); n=tok
            if any(x.isalpha() for x in tok):
                if first and not cap and decap(tok): n=first_alpha(tok,False)
                elif cap: n=first_alpha(tok,True)
            out.append(n); first=False; cap=False; continue
        out.append(c)
        if c in ".?!":
            prev=ch[i-1] if i>0 else None; nxt=ch[i+1] if i+1<len(ch) else None
            dec=c=="." and prev and prev.isdigit() and nxt and nxt.isdigit()
            if not dec and (nxt is None or nxt.isspace()): cap=True
        i+=1
    s="".join(out)
    # There is no special "Rest of the" rewrite. Only ordinary sentence/line
    # capitalization applies, so a mid-sentence continuation stays lowercase.
    state.cap=boundary(s); return s
def process(raw,state=None,strip=True):
    state=state or State(); t=raw
    if strip: t=strip_period(t)
    t=apply_phr(t,PHRASES)
    rules=[(m,("-" if False else r)) for m,r in RULES]
    rules=[(m," - ") if canon(m) in("{hyphen}","{dash}") and r=="-" else (m,r) for m,r in rules]
    t=norm_markers(t,rules,True)
    t=re.sub(r"[ \t]{2,}-(\n|$)",lambda m:" -"+m.group(1),t)
    t=re.sub(r"[ \t]+(-{1,2})[ \t]+",lambda m:" "+m.group(1)+" ",t); t=norm_heads(t)
    if not state.has_emitted_text:
        offset=0
        for line_with_ending in t.splitlines(keepends=True):
            line=line_with_ending[:-1] if line_with_ending.endswith("\n") else line_with_ending
            trimmed=line.strip(" \t")
            if not trimmed:
                offset+=len(line_with_ending)
                continue
            if trimmed.lower() in ("technique:", "findings:", "clinical profile:", "report:", "impression:", "history:"):
                t=t[offset:]
            break
    t=numbers(t)
    result=capitalize(t,state)
    if result.strip(): state.has_emitted_text=True
    return result


if __name__ == "__main__":
    P = process
    group_counts = {1: [0, 0], 2: [0, 0], 3: [0, 0]}  # passed, failed
    def check(group, got, want, label=""):
        ok = got == want
        group_counts.setdefault(group, [0, 0])[0 if ok else 1] += 1
        print(("PASS " if ok else "FAIL ") + f"[group {group}] {label or repr(want)[:60]}" + ("" if ok else f"\n      got : {got!r}\n      want: {want!r}"))
    # ---- group 1: from the Rust tests ----
    check(1,P("no evidence of midline shift {full stop} {newline} multiple lymph nodes {full stop}"),"No evidence of midline shift.\nMultiple lymph nodes.")
    check(1,P("CNS cox {full stop}"),"CNS Koch's.")
    check(1,P("HUvue plus 300"),"HU value +300")
    check(1,P("infection {hyphen} to rule out cox"),"Infection - to rule out Koch's")
    check(1,P("few lymph nodes at left level one B {comma} two {comma} three {full stop}"),"Few lymph nodes at left level Ib, II, III.")
    check(1,P("lesion in segment six {comma} seven and eight of the liver {full stop}"),"Lesion in segment VI, VII and VIII of the liver.")
    check(1,numbers("measures three and four mm"),"measures 3 and 4 mm")
    check(1,numbers("no point of tenderness"),"no point of tenderness")
    check(1,numbers("views one two three four"),"views one two three four")
    check(1,numbers("one hundred and twenty mm"),"120 mm")
    check(1,P("Rest of the Visualised supra and infratentorial neuroparenchyma appears normal {full stop}"),"Rest of the Visualised supra and infratentorial neuroparenchyma appears normal.")
    check(1,P("Rest of the CT {full stop}"),"Rest of the CT.")
    s=State(); process("Rest of the",s); check(1,process("Visualised supra",s),"visualised supra","Rest of the + next chunk")
    check(1,capitalize("1st 3x2 2nd",State()),"1st 3x2 2nd")
    check(1,P("[TECHNIQUE]: plain CT {full stop} [FINDINGS]: no free fluid {full stop}"),"Technique:\nPlain CT.\nFindings:\nNo free fluid.")
    # ---- group 2: residual defects from the v3 report; all must now pass ----
    check(2,seglevel("level tenderness noted"),"level tenderness noted","R1 word starting with a number word after 'level'")
    check(2,seglevel("segment 100 mm"),"segment 100 mm","R1 three-digit number after 'segment'")
    check(2,seglevel("level 3.5 cm"),"level 3.5 cm","R1 decimal after 'level'")
    sp=State(); a=process("infection {hyphen}",sp); check(2,a,"Infection -","R2 spoken hyphen at the END of a chunk (double space)")
    check(2,P("T two weighted image"),"T2 weighted image","R3 'T two' -> T2")
    check(2,numbers("one or two nodules"),"one or two nodules","R4 'one or two' handled consistently")
    check(2,numbers("one to two nodules"),"one to two nodules","R4 'one to two' handled consistently")
    check(2,numbers("one or two, possibly more"),"one or two, possibly more","R4 preserves punctuation after a spoken range")
    check(2,numbers("one to two."),"one to two.","R4 preserves sentence punctuation after a spoken range")
    check(2,P("T one weighted image"),"T1 weighted image","T1 compacting")
    s=State(); process("previous sentence",s); check(2,process("[TECHNIQUE]: plain CT {full stop}",s),"\nTechnique:\nPlain CT.","R6 keeps separator when prior report text exists")
    # ---- group 3: latest bug-hunt report regressions ----
    check(3,seglevel("level two\nB symptoms present"),"level II\nB symptoms present","no newline eaten as suffix")
    check(3,seglevel("level two A few nodes"),"level two A few nodes","uppercase A few article is not a suffix")
    check(3,P("{newline} [TECHNIQUE]: x {full stop}"),"Technique:\nX.","multiple initial blank lines before first heading")
    check(3,P("No free fluid .."),"No free fluid.","duplicate terminal full stop")
    check(3,P("a  --  b"),"A -- b","normalize asymmetric double dash spacing")
    s=State(); check(3,capitalize("the rest of the pancreas.",s),"The rest of the pancreas.","ordinary sentence-start capitalization only")
    s=State(); check(3,capitalize("finding stable the rest of the pancreas.",s),"Finding stable the rest of the pancreas.","no special mid-sentence Rest-of capitalization")
    s=State(); check(3,capitalize("finding stable\nthe rest of the pancreas.",s),"Finding stable\nThe rest of the pancreas.","ordinary line-start capitalization only")
    # Compile blocker is a source-level assertion, not a substitute for rustc.
    src=Path(__file__).resolve().parents[1]/"src-tauri"/"src"/"medical_dictation.rs"
    check(3,"token.as_str()" not in src.read_text(),True,"no unstable str::as_str call on &str")
    utils=Path(__file__).resolve().parents[1]/"src-tauri"/"src"/"utils.rs"
    check(3,'"[REDACTED]"' in utils.read_text() and 'cfg!(debug_assertions)' not in utils.read_text(),True,"dictated text logging is redacted in debug too")
    print("\nSummary:")
    for group, (group_passed, group_failed) in sorted(group_counts.items()):
        label = {1:"baseline",2:"residual defects",3:"latest bug-hunt"}[group]
        print(f"Group {group} ({label}): {group_passed} passed, {group_failed} failed")
    if any(failed for _, failed in group_counts.values()):
        raise SystemExit(1)
