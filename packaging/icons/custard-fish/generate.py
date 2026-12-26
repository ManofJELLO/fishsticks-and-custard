"""Custard fish: draws one taiyaki lying flat, tears it in two, tilts the halves
and turns the whole fish head up, so that it fills the square of an icon.

Writes the SVGs beside it, or into the folder given (needs: pip install skia-pathops).
Then see ../make.sh.
Our own drawing, not traced from a photo. Everything is real outlines (no masks),
so any SVG renderer shows it the same."""
import math, os, re, sys
from pathops import Path, op, PathOp, LineCap, LineJoin, PathVerb
OUT=sys.argv[1] if len(sys.argv)>1 else os.path.dirname(os.path.abspath(__file__)); os.makedirs(OUT,exist_ok=True)
def P(d):
    p=Path(); cur=None
    t=re.findall(r'[MLCQZ]|-?\d+\.?\d*',d); i=0; c=None
    while i<len(t):
        if t[i].isalpha(): c=t[i]; i+=1
        if c=='Z': p.close(); continue
        n={'M':2,'L':2,'Q':4,'C':6}[c]; a=list(map(float,t[i:i+n])); i+=n
        {'M':p.moveTo,'L':p.lineTo,'Q':p.quadTo,'C':p.cubicTo}[c](*a)
        if c=='M': c='L'
    return p
def circ(x,y,r):
    k=.5523*r
    return P(f"M{x-r},{y} C{x-r},{y-k} {x-k},{y-r} {x},{y-r} C{x+k},{y-r} {x+r},{y-k} {x+r},{y} C{x+r},{y+k} {x+k},{y+r} {x},{y+r} C{x-k},{y+r} {x-r},{y+k} {x-r},{y} Z")
def stroke(p,w):
    q=Path(p); q.stroke(w,LineCap.ROUND_CAP,LineJoin.ROUND_JOIN,4); q.convertConicsToQuads(.05); q.simplify(); return q
U=lambda a,b: op(a,b,PathOp.UNION)
D=lambda a,b: op(a,b,PathOp.DIFFERENCE)
def allof(ps):
    r=Path()
    for p in ps: r=U(r,p)
    return r
def tr(p,deg,dx,dy,s=1):
    a=math.radians(deg); c,n=math.cos(a)*s,math.sin(a)*s
    return p.transform(c,n,-n,c,dx,dy)
def d(p):
    f=lambda v:('%.1f'%v).rstrip('0').rstrip('.').replace('-0','0') if abs(v)<.05 else ('%.1f'%v).rstrip('0').rstrip('.')
    o=[]
    for verb,pts in p:
        k={PathVerb.MOVE:'M',PathVerb.LINE:'L',PathVerb.QUAD:'Q',PathVerb.CUBIC:'C',PathVerb.CLOSE:'Z'}[verb]
        o.append(k+' '.join(f(x)+','+f(y) for x,y in pts))
    return ''.join(o)
# ---- the drawing; the tear is at x=0, head to the left, tail to the right
def wavy(pts):
    """A crumbly edge: a smooth curve through the midpoints of pts."""
    o=[f"L{pts[0][0]},{pts[0][1]}"]
    for i in range(1,len(pts)-1):
        (x,y),(u,v)=pts[i],pts[i+1]
        e=(u,v) if i==len(pts)-2 else ((x+u)/2,(y+v)/2)
        o.append(f"Q{x},{y} {e[0]},{e[1]}")
    return " ".join(o)
HT=[(-3,43),(-8,35),(3,28),(-7,18),(4,9),(-6,0),(4,-9),(-6,-18),(4,-27),(-4,-35),(0,-42)]
TT=[(3,42),(8,34),(-3,27),(7,17),(-4,8),(6,-1),(-4,-10),(6,-19),(-4,-28),(4,-35),(0,-40)]
HEAD=P("M0,-42 C-3,-51 -17,-55 -26,-46 C-41,-44 -52,-33 -56,-17 C-63,-17 -68,-9 -63,-2 C-68,3 -66,13 -58,14 C-50,34 -29,46 -3,43 "+wavy(HT)+" Z")
HCUS=P("M-4,-42 L4,-41 C11,-39 11,-31 14,-26 C17,-20 13,-14 16,-8 C18,-1 14,4 15,10 C16,18 12,22 12,29 C11,37 7,44 -1,44 L-6,43 L-14,20 L-14,-30 Z")
TAIL=P("M0,-40 C13,-39 23,-31 30,-19 C32,-32 38,-44 48,-52 C54,-57 62,-54 62,-46 C61,-36 64,-28 68,-20 C70,-14 64,-9 60,-7 C57,-3 57,3 60,7 C64,9 70,14 68,20 C64,28 61,36 62,46 C62,54 54,57 48,52 C38,44 32,32 30,19 C23,31 14,40 3,42 "+wavy(TT)+" Z")
TCUS=P("M4,-40 L-4,-39 C-11,-37 -10,-30 -13,-25 C-16,-19 -12,-13 -15,-7 C-17,0 -13,5 -14,11 C-15,19 -11,22 -11,29 C-10,37 -6,42 1,42 L5,41 L12,20 L14,-30 Z")
EYE=(-39,-16)
HL=["M-29,-27 C-19,-13 -19,10 -30,26","M-62,-1 L-52,0"]
HS=["M-12,-29 C-5,-26 -5,-16 -12,-13","M-11,-8 C-4,-5 -4,5 -11,8","M-12,13 C-5,16 -5,25 -12,28"]
TL=["M39,-18 C41,-28 45,-36 50,-42","M43,-12 C47,-18 52,-21 57,-22","M39,18 C41,28 45,36 50,42","M43,12 C47,18 52,21 57,22"]
TS=["M12,-28 C19,-25 19,-15 12,-12","M12,-8 C19,-5 19,5 12,8","M12,12 C19,15 19,25 12,28","M24,-18 C31,-15 31,-5 24,-2","M24,2 C31,5 31,15 24,18"]
# Clear all the way through where the halves meet, or they look like one fish.
# From above the back, along the tear, to between the custards.
TEAR="M0,-90 L0,-54 Q0,-50 1,-47 Q4,-42 1,-37 Q-3,-31 1,-25 Q4,-20 0,-14 L0,90"
TEAR_W=(4.6,7)   # its width: large sizes, tray sizes
TURN=39   # degrees clockwise: here the fish is as tall as it is wide
def build(small):
    w=5.4 if small else 3.8
    if small:
        hl=[]; tl=[]
        eye=circ(*EYE,8); pupil=Path()
    else:
        hl=[P(x) for x in HL+HS]; tl=[P(x) for x in TL+TS]
        eye=stroke(circ(*EYE,7.6),w); pupil=circ(*EYE,2.4)
    hc=U(allof(stroke(x,w) for x in hl),U(eye,pupil)); tc=allof(stroke(x,w) for x in tl)
    cw=1.35 if small else 1   # thicker custard for tray sizes
    hcus=HCUS.transform(cw,0,0,1,0,0); tcus=TCUS.transform(cw,0,0,1,0,0)
    A,B=30,-36; off=(13*cw-1 if small else 14.5)
    # both halves pivot at the top of the tear; custard faces just touch there
    H=lambda p:tr(p,A,-off,0); T=lambda p:tr(p,B,off,0)
    # each half only on its own side of the tear, and a gap between them
    tear=stroke(P(TEAR),TEAR_W[small])
    left,right=(D(P(f"{TEAR} L{x},90 L{x},-90 Z"),tear) for x in(-200,200))
    H1=lambda p:op(H(p),left,PathOp.INTERSECTION); T1=lambda p:op(T(p),right,PathOp.INTERSECTION)
    ps=dict(head=H1(HEAD),tail=T1(TAIL),hcus=H1(hcus),tcus=T1(tcus),hcut=H(hc),tcut=T(tc))
    ps={k:tr(p,TURN,0,0) for k,p in ps.items()}
    bs=[ps[k].bounds for k in('head','tail','hcus','tcus')]
    x0,y0,x1,y1=min(b[0]for b in bs),min(b[1]for b in bs),max(b[2]for b in bs),max(b[3]for b in bs)
    s=122/max(x1-x0,y1-y0); dx=64-s*(x0+x1)/2; dy=64-s*(y0+y1)/2
    return {k:p.transform(s,0,0,s,dx,dy) for k,p in ps.items()}, s
CRUST,LINE,CUST,CUSTD="#cd843f","#7a4216","#f9c933","#e3a51c"
svg=lambda body,c:f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128" width="128" height="128">\n  <!-- Fishsticks & Custard: the custard fish (taiyaki). {c} -->\n'.replace(' & ',' &amp; ')+body+'</svg>\n'
path=lambda p,f:f'  <path fill="{f}" d="{d(p)}"/>\n'
def write():
  for small in(0,1):
    q,s=build(small); suf='-small' if small else ''
    crust=U(D(q['head'],q['hcut']),D(q['tail'],q['tcut'])); whole=U(q['head'],q['tail'])
    outer=U(q['hcus'],q['tcus'])
    cus=D(outer,whole)
    gap=2.6 if not small else 0
    cusgap=D(cus,stroke(whole,gap*2)) if gap else cus
    rim=3.4 if not small else 6.5
    if small:   # no pixels for a rim: solid custard, set off by a clear gap
        ring=D(cus,stroke(whole,8.6*2))
    else:       # hollow custard inside a rim, as one shape
        ring=D(op(stroke(outer,rim*2),outer,PathOp.INTERSECTION),whole)
    F={}
    F['color']=path(cus,CUST)+path(whole,CRUST)+path(op(U(q['hcut'],q['tcut']),whole,PathOp.INTERSECTION),LINE)
    for n,c in(('dark','#121212'),('light','#ffffff')):
        F['mono-'+n]=path(U(crust,ring),c)
        F['custard-'+n]=path(cusgap,CUST)+path(crust,c)
    for n,b in F.items():
        open(f'{OUT}/custard-fish-{n}{suf}.svg','w').write(svg(b,'For tray sizes, 32 px and under.' if small else 'Drawn for this project.'))
write()
