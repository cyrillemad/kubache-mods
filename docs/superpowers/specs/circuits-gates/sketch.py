"""The sketch that the look of the gates was approved on: masks and colours, style "A". Not part of the mod."""
from PIL import Image, ImageDraw
def h(t): return tuple(int(t[i:i+2],16) for i in (0,2,4))
def mix(a,b,t): return tuple(round(x+(y-x)*t) for x,y in zip(a,b))
OFF=[h("2f0b08"),h("511410"),h("7a2018")]; ON=[h("b3160c"),h("ff3a22"),h("ffb09a")]
ST={ # plate tones dark..light, frame, trace bed, symbol off (edge, fill), rivet
"A":dict(name="А. Камень (как в Project: Red)",p=["b9b8b2","c6c5bf","c9c8c2","d3d2cc"],fr=["8d8c88","b0afa9","e6e5df"],bed="8f8e8b",ed="2b2a30",fl="6a1d16",riv=None),
"B":dict(name="Б. Create: андезит и латунь",p=["3b3f45","43484e","4a5057","535a61"],fr=["6d6e66","8f9188","b3b5aa"],bed="2c2f34",ed="d9a441",fl="5a1a14",riv="e8c36a"),
"C":dict(name="В. Печатная плата",p=["1c4438","21503f","265a47","2c6650"],fr=["143229","1c4438","3a7a62"],bed="16382e",ed="c77a4a",fl="4a1512",riv="c77a4a")}
AND="...####...|.########.|.########.|##########|##########|##########|##########|##########|##########"
OR="....##....|...####...|..######..|.########.|.########.|##########|##########|####..####|##......##"
XOR="....##....|..######..|.########.|##########|##########|###....###|#........#|..######..|###....###"
TRI="....##....|....##....|...####...|...####...|..######..|..######..|.########.|.########.|##########"
MUX="...####...|...####...|..######..|..######..|.########.|.########.|##########|##########|##########"
BOX="##########|##########|##########|##########|##########|##########|##########|##########|##########"
DIAL="##########|##########|##########|##########|##########|##########|##########|##########|##########|##########"
G={"OR":(OR,0,"LBR"),"NOR":(OR,1,"LBR"),"AND":(AND,0,"LBR"),"NAND":(AND,1,"LBR"),"XOR":(XOR,0,"LR"),"XNOR":(XOR,1,"LR"),
"NOT":(TRI,1,"B"),"Буфер":(TRI,0,"B"),"Мульти-\nплексор":(MUX,0,"LBR"),"Импульс":(BOX,0,"B"),"Повтори-\nтель":(DIAL,0,"B")}
def gate(kind,given,out,style,mode="",level=0):
    """Returns rgb grid and height grid (px above the block below)."""
    s=ST[style]; sym,inv,ins=G[kind]; p=[h(c) for c in s["p"]]; fr=[h(c) for c in s["fr"]]
    im=[[None]*16 for _ in range(16)]; H=[[2]*16 for _ in range(16)]; glow=set()
    for y in range(16):
        for x in range(16):
            n=(x*7+y*13+(x*y)%5*3)%11
            im[y][x]=p[0 if n==0 else 3 if n==5 else 1 if (x+y)%2 else 2]
            if min(x,y,15-x,15-y)==0: im[y][x]=fr[2] if (x==0 or y==0) else fr[0]
            elif style=="B" and min(x,y,15-x,15-y)==1: im[y][x]=mix(fr[1],p[0],.0 if (x==1 or y==1) else .25)
    if s["riv"]:
        for x,y in ((1,1),(14,1),(1,14),(14,14)): im[y][x]=h(s["riv"])
    def tr(pts,lit):
        for (x,y) in pts:
            for dx in (-1,0,1):
                for dy in (-1,0,1):
                    X,Y=x+dx,y+dy
                    if 0<=X<16 and 0<=Y<16 and (X,Y) not in done: im[Y][X]=h(s["bed"])
        for (x,y) in pts:
            t=ON if lit else OFF; first=(x in(7,) or y in (7,))
            im[y][x]=t[2] if first and lit and (x+y)%4==0 else t[1] if lit else t[2] if first else t[1]
            done.add((x,y)); 
            if lit: glow.add((x,y))
    done=set()
    sides=kind in("NOT","Буфер")
    o=[(x,y) for x in(7,8) for y in range(0 if "F" not in mode else 2,5)]
    if sides:
        for m,xs,e,c in(("L",range(1,8),1,0),("R",range(8,15),14,15)):
            if m not in mode: o+=[(x,2) for x in xs]+[(e,y) for y in range(2,9)]+[(c,y) for y in(7,8)]
    seg={"L":[(x,y) for x in range(0,4) for y in(7,8)],"R":[(x,y) for x in range(12,16) for y in(7,8)],"B":[(x,y) for x in(7,8) for y in range(11,16)]}
    for i in ins:
        if i not in mode: tr(seg[i],i in given)
    tr(o,out)
    ed,fl=h(s["ed"]),h(s["fl"]); g=sym.split("|"); oy=3 if sym==DIAL else 4
    has=lambda a,b:0<=a<10 and 0<=b<len(g) and g[b][a]=="#"
    for y in range(len(g)):
        for x in range(10):
            if not has(x,y): continue
            rim=not all(has(x+a,y+b) for a,b in((1,0),(-1,0),(0,1),(0,-1)))
            X,Y=x+3,y+oy
            thin=sym==XOR and y>=6
            lit_=out and kind not in("Импульс","Повтори-\nтель","Мульти-\nплексор")
            if rim: c=mix(ed,(255,255,255),.25 if s["riv"] else .1) if not has(x-1,y) or not has(x,y-1) else mix(ed,(0,0,0),.25)
            else: c=ON[1] if lit_ else fl
            if rim and sym==XOR and False: pass
            im[Y][X]=c; H[Y][X]=3
            if not rim and lit_: glow.add((X,Y))
    def dot(x,y,lit):
        im[y][x]=ON[1] if lit else OFF[2]
        if lit: glow.add((x,y))
    dark=h("1e1a1c")
    if sym in(MUX,BOX,DIAL):
        for y in range(len(g)):
            for x in range(10):
                if has(x,y) and all(has(x+a,y+b) for a,b in((1,0),(-1,0),(0,1),(0,-1))): im[y+oy][x+3]=dark
    if sym==MUX:
        up="B" in given
        L=[(4,11),(5,11),(5,10),(6,9),(6,8),(7,7),(7,6),(7,5)]; R=[(15-x,y) for x,y in L]
        for q in (R if up else L): im[q[1]][q[0]]=h("4b2a28")
        for q in (L if up else R): dot(*q,out)
    if sym==BOX:
        for q in [(4,10),(5,10),(6,10),(6,9),(6,8),(6,7),(6,6),(7,6),(8,6),(9,6),(9,7),(9,8),(9,9),(9,10),(10,10),(11,10)]: dot(*q,out)
    if sym==DIAL:
        for n in range(9):
            for a in(0,1):
                for b in(0,1):
                    X,Y=4+n%3*3+a,4+n//3*3+b
                    im[Y][X]=(ON[1] if out else h("e8d9b0")) if n<=level else h("3a3336")
                    if n<=level and out: glow.add((X,Y))
    if inv: # the torch of an inverter
        for x in range(6,10):
            for y in range(1,5):
                c=(x in(7,8) and y in(2,3))
                if (x in(6,9) and y in(1,4)): continue
                im[y][x]=(ON[2] if out else OFF[2]) if c else ed
                H[y][x]=4 if c else 3
                if c and out: glow.add((x,y))
    return im,H,glow
def flat(g,k):
    im=Image.new("RGB",(16,16)); [im.putpixel((x,y),g[0][y][x]) for y in range(16) for x in range(16)]
    return im.resize((16*k,16*k),Image.NEAREST)
def bloom(im,pts,r):
    from PIL import ImageFilter,ImageChops
    m=Image.new("RGB",im.size); d=ImageDraw.Draw(m)
    for b in pts: d.polygon(b,fill=(150,25,10))
    return ImageChops.add(im,m.filter(ImageFilter.GaussianBlur(r)))
def iso(C,H,G,a,bg):
    n,m=len(C[0]),len(C); W=(n+m)*a+20; HH=(n+m)*a//2+12*a+20
    im=Image.new("RGB",(W,HH),bg); d=ImageDraw.Draw(im); gl=[]
    P=lambda x,y,z:(10+(x-y+m)*a,10+8*a+(x+y)*a/2-z*a*1.0)
    for y in range(m):
        for x in range(n):
            c=C[y][x]; z=H[y][x]
            if c is None: continue
            nx=H[y][x+1] if x+1<n else 0; ny=H[y+1][x] if y+1<m else 0
            if nx<z: d.polygon([P(x+1,y,z),P(x+1,y+1,z),P(x+1,y+1,nx),P(x+1,y,nx)],fill=mix(c,(0,0,0),.42))
            if ny<z: d.polygon([P(x,y+1,z),P(x+1,y+1,z),P(x+1,y+1,ny),P(x,y+1,ny)],fill=mix(c,(0,0,0),.25))
            q=[P(x,y,z),P(x+1,y,z),P(x+1,y+1,z),P(x,y+1,z)]; d.polygon(q,fill=c)
            if (x,y) in G: gl.append(q)
    return bloom(im,gl,a*1.3)
