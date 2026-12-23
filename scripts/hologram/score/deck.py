from studio import Song,midi
from orchestra import harmony,strings,cascade,hits,ostinato

stones=harmony("""
D2 A2 D3 A3 E4 | G2 D3 B3 D4 A4 | E2 B2 G3 B3 E4 | A2 E3 A3 D4 E4
""")
bridge=harmony("""
D2 A2 F#3 A3 E4 | G2 D3 G3 B3 D4 | E2 B2 G3 D4 G4 | D2 A2 D3 F#3 A3 |
B2 F#3 A3 D4 F#4 | G2 D3 B3 D4 G4 | E2 B2 G3 B3 D4 | A2 E3 G3 A3 E4
""")
water=bridge[:4]+harmony("""
G2 D3 B3 D4 G4 | E2 B2 G3 D4 E4 | A2 E3 A3 D4 E4 | D2 A2 D3 F#3 A3
""")
paper=harmony("""
G2 D3 A3 B3 D4 | A2 E3 G3 C#4 E4 | F#2 C#3 F#3 A3 D4 | B2 F#3 B3 D4 F#4 |
G2 D3 G3 B3 E4 | D2 A2 F#3 D4 A4 | C3 G3 C4 E4 G4 | A2 E3 A3 D4 E4
""")
path=harmony("""
E2 B2 G3 B3 E4 | G2 D3 G3 B3 D4 | A2 E3 G3 A3 E4 | D2 A2 F#3 A3 E4 |
B2 F#3 B3 D4 F#4 | F#2 C#3 A3 D4 F#4 | E2 B2 G3 B3 D4 | A2 E3 G3 C#4 E4
""")
lantern="""
A42! B4 D53~ B4 A4 | G43~ E4 D42 -2 | E4 G4 B43~ A4 G42 | A45> - D4 E4 |
F#43 A4 B42 D52 | E53 D5 B42 G42 | A42 G4 E43~ D4 E4 | A44> -2 G4 A4
"""
maple="""
B43~ D5 A42 G42 | E43~ D4 B32 -2 | E42 G4 B43 A4 G4 | A44> D42 E42 |
G43~ A4 B42 G42 | E43 G4 D42 B32 | A32 D42 E43 D4 | D46> -2
"""
procession="""
B42! D52 E53 D5 | C#53~ B4 A42 E42 | F#43 A4 D53~ A4 | B44~ -2 A4 B4 |
D52! E53 D5 B4 G4 | A43~ B4 F#42 D42 | E4 G4 C53 B4 G42 | A45> -3
"""
pool="""
E43 G4 B43~ A4 | G45> - D4 E4 | A42! G4 E43 D4 E4 | F#45> -3 |
B43 D5 E52 D52 | A43 B4 D52 A42 | G43~ E4 D42 B32 | A33~ D4 E42 G42
"""

def waterline(s,bars,start,gain,movement):
    for i,ch in enumerate(bars):
        k=start+i
        wide=movement in ('festival','home')
        s.put(k,0,'low',ch[0]+12,1.838,.429*gain,.13)
        if wide:
            s.put(k,0,'bass',ch[0],1.963,.533*gain)
            s.put(k,2.5,'low',ch[1],.784,.427*gain,.14)
        s.put(k,0,'harp',ch[1],1.976,.345*gain,-.52)
        s.put(k,1.5,'harp',ch[3],1.817,.312*gain,-.43)
        s.put(k,2,'harp',ch[2],1.683,.273*gain,-.49)
        if movement in ('pool','festival','home'):
            s.put(k,3,'folk',ch[4],1.333,.191*gain,.462)
            if i%2==1:s.put(k,3.5,'folk',ch[3],.964,.163*gain,.46)
        if movement in ('walk','pool','prologue'):
            s.put(k,2.5,'soft',ch[4],1.38,.287*gain,.37)
            if i%2==0:s.put(k,3.25,'soft',ch[3]+12,.897,.18*gain,.34)
        if movement in ('walk','festival','home'):
            hits(s,k,'wood','---4--2-' if i%2 else '5------2',55,.151*gain,.619)
            hits(s,k,'rim','-----4--' if i%2 else '---3----',54,.122*gain,-.567)
            hits(s,k,'earth','8-------' if i%2==0 else '3----5--',61,.23*gain,.01)
        if wide:
            hits(s,k,'mallet','5----4--' if i%2 else '----4--3',[56,65,68],.218*gain,.193)
            s.chord(k,1.5,'pluck',ch[2:],.624,.136*gain,-.406)
            s.chord(k,3,'pluck',ch[2:4],.489,.167*gain,-.49)
        if movement in ('rise','pool'):
            cascade(s,k,1.96,'zither',[ch[3],ch[4],ch[3]+12],.221,.157*gain,.35,hold=.842)

def flick(s,b,t,notes,g=.277,pan=.084):
    player=notes.split()
    for j,n in enumerate(player):
        s.put(b,t-(len(player)-j)*.106,'zither',n,.251,g*(.61+j*.094),pan,jitter=.003,wet=1.4)

def deck():
    tempi=[
        82,84,86,80,
        86,87,87,84,86,89,87,83,
        88,89,91,88,89,90,88,82,
        91,93,94,91,93,93,87,80,
        81,84,86,82,85,87,86,82,
        88,89,91,89,90,88,83,78]
    s=Song('deck','Maple Boats',tempi,seed=792,room=(.018,1.864),wet=1.342)
    waterline(s,stones,0,.907,'prologue')
    s.line(0,'zither',"""
    A43 B4 D52 -2 | B43 A4 G42 D42 | E42 G4 B43 A4 G4 | A44> -2 D4 E4
    """,.386,.093,gate=.952)
    flick(s,0,2,'E4 G4 A4 B4')
    flick(s,2,1.5,'G4 A4')
    s.line(0,'flute',"""
    -8 | -4 B42 D52 | G45> -3 | E44> -2 G4 A4
    """,.343,-.246,wet=1.552)
    s.line(0,'cello',"""
    D34~ A34 | B34 G34 | E36> -2 | A32 E32 A32 -2
    """,.228,.361,gate=.992)
    waterline(s,bridge,4,1,'walk')
    s.line(4,'flute',lantern,.668,-.061,gate=.974,wet=1.246)
    s.line(4,'zither',"""
    D42 A42 -4 | B32 D42 G42 A4 B4 | E42 -3 B3 D4 E4 | A44> -4 |
    D42 F#42 A42 -2 | G42 B42 D52 -2 | E43 D4 B32 G32 | A32 E42 A42 E42
    """,.246,.318)
    s.line(4,'viola',"""
    F#34 A34 | D44~ B34 | G34 E34 | F#35> -3 |
    F#34 A34 | B34~ G34 | E34 B34 | A35> -3
    """,.235,.373,gate=1.018)
    strings(s,8,bridge[4:],.153,False,True)
    flick(s,7,0,'D4 E4 G4',.255,.32)
    flick(s,11,2,'A3 B3 D4 E4 G4',.217,.32)
    waterline(s,water,12,.957,'rise')
    s.line(12,'zither',maple,.354,.021,gate=.988)
    s.line(12,'fiddle',maple,.252,-.262,gate=1.04,wet=1.57)
    s.line(12,'flute',"""
    F#44~ E42 D42 | -4 G43 B4 | D53 B4 G42 -2 | F#43> -5 |
    B43~ G4 D42 G42 | -4 G42 B42 | A43~ G4 E42 A42 | F#45> -3
    """,.316,.309,gate=.983)
    s.line(12,'cello',"""
    A35 F#32 E3 | G34~ B32 G32 | E34~ G34 | A34 F#34 |
    G32 B32 D44 | E44 B32 G32 | A34~ E34 | D34> -4
    """,.317,.12,gate=1.046)
    flick(s,12,1.5,'G4 A4 B4')
    flick(s,14,1.5,'E4 G4 A4')
    flick(s,16,2,'E4 G4 A4')
    flick(s,19,0,'G4 E4')
    hits(s,18,'earth','5-----4-',58,.238)
    hits(s,19,'mallet','7----456',[52,57,59,67],.261)
    cascade(s,19,2.612,'harp','D3 A3 D4 E4 G4 A4 B4',.195,.411,-.46,1.294)
    waterline(s,paper,20,.995,'festival')
    s.line(20,'flair',procession,.442,.043,gate=.989)
    s.line(20,'violin',procession,.449,-.263,gate=1.033)
    s.line(20,'zither',"""
    G42 B42 D52 -2 | -3 E4 A42 E42 | A42 D52 F#52 -2 | D52 A42 B42 -2 |
    G42 B42 E52 D52 | -4 A42 D52 | E42 G42 C52 -2 | E42 A42 -2 G4 E4
    """,.223,.361,gate=.841)
    s.line(20,'horn',"""
    G44~ B44 | A46> -2 | A44~ F#44 | F#46> -2 |
    G44~ B42 G42 | F#44 E42 D42 | G44 C44 | E45> -3
    """,.222,.274,gate=.987,offset=-12,wet=1.682)
    strings(s,20,paper,[.146,.171,.184,.158,.192,.169,.184,.151],False)
    s.put(20,0,'splash',53,3.33,.076,.38)
    flick(s,22,2,'A4 B4 D5 E5',.184,.38)
    flick(s,26,2,'G4 A4 B4',.176,.38)
    cascade(s,27,1.632,'harp','E4 A4 E5 A5',.326,.373,-.19,1.445)
    waterline(s,path,28,.807,'pool')
    s.line(28,'soft',pool,.755,-.078,gate=.978)
    s.line(28,'reed',pool,.327,.154,gate=.994,wet=1.484)
    s.line(28,'cello',"""
    G34 B34 | D44 B32 G32 | E34~ A34 | D36> -2 |
    F#34~ B34 | A34 F#32 D32 | E34 G34 | A34> E32 A32
    """,.257,.355,gate=1.01)
    s.line(32,'flute',"""
    D54 B44 | F#54~ D52 A42 | B43 D5 E52 G52 | A55> -3
    """,.29,-.38,wet=1.533)
    strings(s,33,path[5:],[.13,.156,.176],False)
    hits(s,35,'mallet','------34',58,.213)
    flick(s,36,0,'A3 B3 D4 E4 G4',.237,.08)
    waterline(s,water,36,.988,'home')
    s.line(36,'flute','|'.join(lantern.split('|')[:4]),.581,-.023,gate=.973)
    s.line(36,'zither', '|'.join(lantern.split('|')[:4]),.231,.176,gate=.855)
    s.line(36,'violin',"""
    F#44~ A44 | B43 G4 D44 | E44~ B44 | F#44> -4
    """,.284,-.428,gate=1.038)
    s.line(40,'flute',maple.split('|',4)[4],.533,.041,gate=.985)
    s.line(40,'zither',maple.split('|',4)[4],.249,.181)
    s.line(40,'violin',"""
    D54~ B44 | B44 G42 E42 | E44~ A44 | F#44> -4
    """,.277,-.476,gate=1.045)
    strings(s,36,water,[.179,.179,.195,.161,.173,.184,.182,.136],False)
    flick(s,38,1,'E4 G4 A4')
    flick(s,40,2,'E4 G4 A4')
    s.line(42,'soft',"""
    E42 A42 E52 A42 | D52 A42 D42 E42
    """,.303,-.38,wet=1.5)
    cascade(s,43,2.52,'harp','D3 A3 D4 E4 A4',.277,.279,-.53,1.248)
    return s

if __name__=='__main__':deck().render()
