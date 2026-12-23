from studio import Song
from orchestra import harmony,strings,cascade,hits,ostinato

home=harmony("""
D2 A2 D3 F#3 A3 | F#2 D3 A3 D4 F#4 | G2 D3 G3 B3 D4 | A2 E3 G3 C#4 E4 |
B2 F#3 B3 D4 F#4 | F#2 C#3 A3 C#4 F#4 | G2 D3 A3 B3 D4 | A2 E3 G3 C#4 E4
""")
porch=home[:1]+home[2:4]+home[:1]
turn=home[:4]+harmony("""
G2 D3 B3 D4 G4 | F#2 D3 A3 D4 F#4 | A2 E3 G3 C#4 E4 | D2 A2 F#3 A3 D4
""")
cross=harmony("""
B2 F#3 B3 D4 F#4 | A2 E3 A3 C#4 E4 | G2 D3 G3 B3 D4 | D2 A2 F#3 A3 D4 |
E2 B2 G3 B3 E4 | B2 F#3 B3 D4 F#4 | G2 D3 B3 D4 F#4 | A2 E3 G3 C#4 E4
""")
hill=harmony("""
G2 D3 G3 B3 D4 | D2 A2 F#3 A3 D4 | A2 E3 A3 C#4 E4 | B2 F#3 B3 D4 F#4 |
G2 D3 G3 B3 D4 | F#2 D3 A3 D4 F#4 | E2 B2 G3 B3 D4 | A2 E3 G3 C#4 E4
""")
hook="""
D42! F#4 A42~ A4 B4 A4 | F#43~ E4 D42 -2 | G42~ F#4 E4 D42 B32 | C#43~ D4 E42 F#4 A4 |
B42! A4 F#42~ D4 E4 F#4 | A43~ F#4 E42 C#42 | D42 B32 D4 E4 F#4 G4 | E45> - D4 E4
"""
answer="""
D42! F#4 A42~ A4 B4 A4 | F#43~ E4 D42 - A3 | B33~ D4 G42 F#4 E4 | C#43~ D4 E42 F#4 A4 |
B42 D52! B4 A4 G42 | A43 F#4 D42 - B3 | A32 C#4 D4 E42 C#42 | D46> -2
"""
breaks="""
F#43~ D4 B32 - D4 | E43 F#4 E42 C#42 | D43 G4 B43~ A4 | F#44> D42 -2 |
G42! B42 B4 A4 G4 E4 | F#43 D4 B33~ D4 | E42 G42 F#42 E4 D4 | C#44> -2 E4 F#4
"""
high="""
G44< B42 D52 | A43 B4 A42 F#42 | E43 F#4 A4 E4 F#4 A4 | B44~ F#42 D42 |
G43~ A4 B42 D52 | A43 F#4 D42 A32 | B33~ D4 E42 G42 | A44> - A3 B3 C#4
"""

def band(s,b,chords,style,force):
    for j,ch in enumerate(chords):
        k=b+j
        base=ch[0]
        fifth=ch[1]-12 if ch[1]>44 else ch[1]
        if fifth<30:fifth+=12
        foot=style in ('fiddle','high','out','hoedown')
        picked=style in ('porch','breaks','tag')
        s.put(k,0,'bass2',base,1.21,.867*force,.03)
        s.put(k,2,'bass' if picked else 'bass2',fifth,.98,.71*force,.04)
        if j%4 in [1,3] and style!='porch':
            nextone=chords[(j+1)%len(chords)][0]
            if style!='breaks':
                s.put(k,3.5,'bass',nextone-(1 if j%4==3 else 2),.389,.432*force)
        tones=ch[2:]
        if k in [0,4,12,36]:tones=[i+12 for i in tones]
        if picked:
            notes=[max(ch[1]+12,50),*tones,tones[0]+12]
            ostinato(s,k,'folk',notes,'01234213' if j%2==0 else '01-32412',.317*force,-.459,length=.736)
            s.chord(k,1.5,'strum',tones[1:],.552,.132*force,.48,strum=.014)
            s.chord(k,3,'folk',tones,.568,.164*force,.26)
        else:
            for i,weight in ((0,.47),(1,.872),(1.5,.481),(2.5,.612),(3,.974),(3.5,.38)):
                n=tones if i%1==0 else tones[1:][::-1]
                s.chord(k,i,'folk',n,.411 if i in (1,3) else .355,.209*weight*force,-.433,strum=.018)
                if i in (1,3):s.chord(k,i,'strum',tones[1:],.293,.107*weight*force,.38,strum=.021)
        if foot:
            hits(s,k,'kick','7---6--3' if j%2 else '8---6---',57,.45*force)
            hits(s,k,'cajon','4--2--3-' if j%2 else '4---3--2',[53,62],.309*force,.09)
            hits(s,k,'clap','--5---7-' if j%4!=3 else '--6---63',[58,62,59,61],.169*force,-.122)
            hits(s,k,'tap','--6---5-',54,.235*force,.26)
            if style!='fiddle':
                hits(s,k,'tamb','------6-' if j%2 else '--3---5-',57,.071*force,.534)
        if style not in ('porch','tag'):
            hits(s,k,'shaker','31534363' if j%2 else '53634562',[57,60,62],.112*force,.58)
        if style=='breaks':
            hits(s,k,'cajon','8--35---',[51,60],.36*force)
            hits(s,k,'earth','6-------' if j%2==0 else '----4---',49,.39*force,.18)
        if style in ('high','hoedown'):
            for t in (1,3):
                s.chord(k,t,'spic',tones,.36,.167*force,-.54,strum=.002)
            if j%2==0:
                s.put(k,0,'cspic',ch[1],.681,.417*force,.39)
                s.put(k,2.52,'cspic',ch[1],.372,.255*force,.39)
        if style=='out':
            s.put(k,0,'grand',ch[1],.793,.297*force,-.164)
            s.chord(k,1,'grand',tones,.52,.186*force,-.18)
            s.chord(k,2.53,'grand',tones[::-1],.562,.238*force,-.18)

def columns():
    tempi=[
        96,99,100,99,101,103,103,101,103,104,101,98,
        103,104,106,103,104,105,103,99,96,98,99,97,
        97,99,100,96,101,102,104,102,105,106,103,99,
        104,106,107,105,106,104,102,98,105,106,104,100,
        99,97,91,94]
    s=Song('columns','Six Miles to Sunshine',tempi,4,.541,seed=47,room=(.021,1.37),wet=1.04)
    band(s,0,porch,'porch',.97)
    s.line(0,'strum',"""
    D42 F#4 A42 A4 B4 A4 | G42 D4 B32 D4 E4 G4 |
    A42! E4 C#42 E4 F#4 E4 | D42 A32 D42 -2
    """,.432,-.068,gate=.793)
    s.line(0,'accordion',"""
    -8 | -4 B32 D42 | C#43 E4 A42 C#42 | D44> - A3 B3 C#4
    """,.329,.21,gate=.957,wet=1.4)
    hits(s,1,'cajon','8---7---',56,.346)
    hits(s,2,'cajon','7--37--3',[54,62],.365)
    hits(s,3,'clap','--4---74',58,.202)
    hits(s,3,'kick','7---6---',57,.408)
    band(s,4,home,'fiddle',.998)
    s.line(4,'fiddle',hook,.635,-.113,gate=.981)
    s.line(4,'folk',hook,.301,-.216,gate=.83)
    s.line(4,'accordion',"""
    -8 | -4 A32 D4 F#4 | B34> -4 | -4 A33 E4 |
    D44> -4 | -4 A32 C#42 | B34> -4 | C#42 E42 -4
    """,.238,.332,gate=.934)
    s.line(8,'cello',"""
    B32 D42 F#42 E42 | C#42 A32 F#34 | G32 B32 D44 | A34> G32 E32
    """,.214,.39,gate=1)
    band(s,12,turn,'out',1.042)
    s.line(12,'accordion',answer,.432,.054,gate=.943,wet=1.33)
    s.line(12,'strum',answer,.187,-.305,gate=.788)
    s.line(12,'fiddle',"""
    F#44> D42 -2 | -4 A42 F#42 | G42 D42 B34~ | A33 C#4 E42 -2 |
    G43~ F#4 E42 D42 | F#42 A42 -4 | E43~ F#4 G42 E42 | D44> -2 F#4 A4
    """,.34,-.46,gate=.978)
    strings(s,16,turn[4:],[.159,.179,.21,.146],False)
    hits(s,19,'tom','----4-63',[57,52,49],.283,.16)
    band(s,20,cross,'breaks',.938)
    s.line(20,'fiddle',breaks,.543,-.16,gate=.973)
    s.line(20,'cello',breaks,.387,.156,offset=-12,gate=.984)
    s.line(20,'horn',"""
    D44~ F#44 | A34> C#44 | B34~ G34 | A36> -2 |
    B34 E44 | D44~ B34 | G34 B32 D42 | E45> -3
    """,.231,.356,gate=.962,wet=1.46)
    s.line(20,'strum',"""
    -4 D42 F#42 | -4 C#4 E4 F#4 A4 | -8 | -4 A32 B3 D4 |
    E42 B42 -4 | -5 D4 F#4 A4 | B42 G42 D42 B32 | A36> -2
    """,.248,.462)
    strings(s,24,cross[4:],[.16,.179,.2,.219],True)
    hits(s,27,'clap','--4---74',59,.17)
    hits(s,27,'cajon','---3--64',[54,59],.344)
    band(s,28,hill,'high',1.036)
    s.line(28,'violin',high,.559,-.218,gate=1.041)
    s.line(28,'flute',high,.326,.058,gate=.977)
    s.line(28,'accordion',"""
    D44> -4 | -4 F#42 D42 | C#44 E44 | D45> -3 |
    B34 D42 G42 | F#44~ -4 | E42 D42 B32 D42 | E44> -4
    """,.24,.357,gate=.942)
    strings(s,28,hill,[.189,.217,.179,.164,.18,.193,.19,.208],False)
    s.line(28,'grand',"""
    G32 B32 D42 B42 | A44 D42 F#42 | E42 A42 C#52 E52 | D54 B44 |
    B42 G42 D42 B32 | A32 D42 A42 F#42 | G42 E42 B32 D42 | C#42 E42 G42 E42
    """,.313,.38)
    s.put(28,0,'splash',55,2.47,.104,.45)
    s.put(35,2,'tom',55,.521,.228,.23)
    s.put(35,2.5,'tom',50,.521,.232,.17)
    s.put(35,3,'tom',46,.611,.265,.11)
    band(s,36,home,'hoedown',1.066)
    s.line(36,'fiddle',hook,.476,-.176,gate=.997)
    s.line(36,'accordion',hook,.305,.158,gate=.938)
    s.line(36,'violin',"""
    F#42 A42 D54 | A43~ G4 F#42 A42 | B43~ A4 G42 D42 | E42 A42 C#54 |
    D53~ A4 F#42 A42 | C#53~ A4 F#42 E42 | G42 D42 G42 B42 | A45> -3
    """,.314,-.489,gate=1.04)
    s.line(36,'strum',"""
    -6 D4 E4 | F#42 D42 A3 D4 E4 F#4 | G42 B32 D42 B32 | A34> -4 |
    F#42 A42 -4 | -4 A32 C#42 | B33 D4 G4 F#4 E4 D4 | C#42 A32 C#42 E42
    """,.206,.376)
    strings(s,40,home[4:],.161,False)
    s.put(36,0,'splash',54,2.72,.092,.44)
    band(s,44,turn[4:],'out',1)
    s.line(44,'fiddle',answer.split('|',4)[4],.582,-.078,gate=.98)
    s.line(44,'accordion',"""
    G44> - A4 G4 E4 | F#43 D4 A32 F#42 | E42 G42 F#42 E42 | D44> -4
    """,.274,.263)
    strings(s,44,turn[4:],[.176,.219,.209,.16],False)
    s.chord(47,0,'grand','D3 A3 F#4 A4 D5',2,.271,-.153,strum=.023)
    band(s,48,porch,'tag',.809)
    s.line(48,'fiddle',"""
    D42 F#4 A43 B4 A4 | G43 D4 B32 -2 | C#42 D42 E43 C#4 | D46> -2
    """,.434,-.127,gate=.992)
    s.line(48,'strum',"""
    -4 A32 D42 | B32 D42 G42 D42 | E42 C#42 A32 C#42 | D44> - A3 B3 C#4
    """,.32,.197)
    s.line(48,'cello',"""
    F#34~ A34 | B34 G34 | E34 A34 | D34> -4
    """,.262,.382)
    s.put(51,0,'cajon',55,.87,.225)
    return s

if __name__=='__main__':columns().render()
