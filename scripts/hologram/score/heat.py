from studio import Song
from orchestra import harmony,strings,hits,cascade,ostinato

port=harmony("""
F2 C3 A3 E4 G4 | A2 E3 G3 C#4 E4 | D2 A2 F3 C4 E4 | G2 D3 F3 B3 E4 |
G2 D3 Bb3 D4 F4 | C2 G2 Bb3 E4 A4 | F2 C3 A3 D4 G4 | C2 G2 Bb3 D4 E4
""")
sea=port[:4]+harmony("""
Bb2 F3 A3 C4 D4 | G2 D3 F3 Bb3 D4 | C2 G2 Bb3 E4 G4 | F2 C3 A3 D4 F4
""")
tide=harmony("""
Bb2 F3 A3 C4 D4 | B2 F3 Ab3 D4 F4 | F2 C3 A3 C4 E4 | D2 A2 F#3 C4 E4 |
G2 D3 F3 Bb3 D4 | C2 G2 Bb3 D4 E4 | A2 E3 G3 C4 E4 | D2 A2 F#3 C4 E4
""")
moon=harmony("""
G2 D3 F3 Bb3 D4 | C2 G2 Bb3 E4 A4 | A2 E3 G3 C4 E4 | D2 A2 F#3 C4 E4 |
G2 D3 F3 A3 Bb3 | Bb2 F3 Ab3 C4 Db4 | F2 C3 A3 D4 G4 | C2 G2 Bb3 D4 E4
""")
sunrise="""
- C52 D5 C52 A4 G4 | E43 G4 A42 C#52 | D53 C5 A42 F4 E4 | - D42 E4 G42 A42 |
Bb42 D53~ C5 Bb4 G4 | A42 G4 E43 D4 C4 | F45> - G4 A4 | Bb42 G42 E42 -2
"""
west="""
- A42 C5 D53 E5 | C#52 A42 G42 C#52 | D53 C5 A42 - E4 | G43 A4 B42 D52 |
C53 A4 F42 D42 | G42 A4 Bb42 A4 G42 | E43 G4 C52 G42 | F45> -2 A4
"""
high="""
D53 C5 Bb42 F42 | Ab42 B42 D53 F5 | E53 C5 A42 G4 A4 | C53~ A4 F#42 E42 |
D42 F4 A42 Bb4 D52 | E53 D5 C52 A4 G4 | E42 A4 C53 B4 A4 | F#43~ A4 D52 A42
"""
glint="""
Bb43~ D5 F52 D52 | E54~ C52 A42 | G42 A4 C53 E5 D5 | C53~ A4 F#42 D42 |
- D42 F4 Bb43 A4 | Ab43 Bb4 Db52 C52 | A43 C5 F52 D52 | C53 A4 G42 E42
"""

def drift(s,start,chords,mood,weight):
    for i,ch in enumerate(chords):
        b=start+i
        root=ch[0]
        shade=mood=='shade'
        full=mood in ('sun','sail')
        g=weight
        fifth=ch[1]-12 if ch[1]>45 else ch[1]
        if fifth<30:fifth+=12
        s.put(b,0,'bass2',root,1.117,.886*g,.024)
        s.put(b,2,'bass2',fifth,1.014,.737*g,.028)
        if not shade:
            s.put(b,1.5,'bass',root,.34,.434*g,.015)
            s.put(b,3.5,'bass',fifth if i%2==0 else chords[(i+1)%len(chords)][0]-1,.35,.451*g,.029)
        for n,(t,d,gain) in enumerate(([(0,.871,.797),(1.5,.724,.843),(2.5,.48,.627),(3.5,.55,.65)] if i%2==0 else [(.5,.492,.681),(1,.762,.801),(2,.714,.779),(3,.813,.793)])):
            shape=ch[2:] if n%2==0 else ch[2:][::-1]
            s.chord(b,t,'folk',shape,d,.286*gain*g,-.394,strum=.014,wet=1.15)
            if mood in ('sail','sun','glow') and n<3:
                s.chord(b,t,'soft',shape,d,.148*gain*g,.37,strum=.009)
        if shade:
            hits(s,b,'cabasa','--3---3-',52,.059*g,.41)
            s.put(b,0,'harp',ch[1],1.983,.364*g,.34)
            cascade(s,b,1.481,'harp',ch[2:],.49,.219*g,.354,1.388)
        else:
            hits(s,b,'kick','7--46--4',59,.357*g,.029)
            hits(s,b,'rim','---4--5-' if i%2 else '4--4--3-',[53,55,58,59],.126*g,.253)
            hits(s,b,'shaker','36453754' if i%2==0 else '26533754',[57,61,58,63],.119*g,-.529)
            hits(s,b,'conga','---3--64' if i%2 else '--4--3--',[57,61,67,63],.178*g,.466)
            if full:
                hits(s,b,'broom','--5---6-',59,.134*g,.173,length=.592)
                hits(s,b,'ride2','4-23--3-' if i%2 else '4-3--32-',[55,54,59],.105*g,.347,length=1.28)
            if i%4==3:
                hits(s,b,'bongo','-----434',[58,62,67],.172*g,-.267)
        if mood=='sail':
            s.put(b,0,'grand',ch[1],1.648,.239*g,.285)
            s.put(b,2.5,'vibes',ch[3]+12,1.274,.139*g,-.369)
            s.put(b,3.5,'vibes',ch[4]+12,.781,.148*g,-.362)

def heat():
    tempi=[
        85,87,87,85,88,89,87,83,87,89,90,88,89,91,87,84,
        90,91,93,92,93,94,91,86,84,85,87,85,86,85,83,80,
        87,89,91,89,90,91,87,85,86,87,84,80]
    s=Song('heat','Saturday at the Light',tempi,4,.505,seed=643,room=(.029,1.53),wet=1.131)
    drift(s,0,port,'blue',1)
    s.line(0,'sax',sunrise,.487,-.066,gate=.942,wet=1.279,lag=.021)
    s.line(0,'vibes',"""
    A42 -2 E52 C52 | A43> -3 E42 | F42 -2 C52 A42 | D52 B42 G42 -2 |
    G42 -2 F52 D52 | E53 C5 A42 E42 | - C52 A4 F42 C42 | D42 E42 G42 A42
    """,.295,.361,gate=.967,wet=1.34)
    s.line(0,'grand',"""
    C42! -6 | -4 C#42 E42 | D43> -5 | -6 B32 |
    Bb32 D42 -4 | -4 E42 G42 | A43 G4 F42 -2 | C44 -4
    """,.309,-.191)
    strings(s,4,port[4:],.112,False,True)
    drift(s,8,sea,'glow',1.024)
    s.line(8,'vibes',west,.493,.071,gate=.985)
    s.line(8,'flute',west,.351,-.179,gate=.968,wet=1.289)
    s.line(8,'sax',"""
    A43 G4 F42 E42 | -2 E42 G42 A42 | F42 A42 C52 A42 | G45> -3 |
    D43 F4 A42 F42 | -2 D42 F42 Bb42 | G43 E4 C42 -2 | A33 C4 F42 -2
    """,.274,.283,gate=.928,lag=.016)
    strings(s,12,sea[4:],[.138,.159,.183,.142],False)
    drift(s,16,tide,'sail',1.069)
    s.line(16,'trumpet',high,.418,.038,gate=.926,wet=1.444,lag=.017)
    s.line(16,'reed',high,.269,-.238,gate=.95,offset=-12)
    s.line(16,'sax',"""
    F43 A4 D53 C5 | B43 Ab4 F42 D42 | C42 F42 A43 E4 | F#44~ A42 -2 |
    Bb43 A4 G42 D42 | E43 G4 C52 A4 G4 | C43 E4 G42 E42 | D45> -3
    """,.27,.357,gate=.945)
    s.line(16,'violin',"""
    A44 D54 | D56> -2 | C54~ A44 | A46 -2 |
    G46 D52 | C54~ G44 | E44 A44 | A46> -2
    """,.176,-.432,gate=1.042)
    strings(s,20,tide[4:],.132,False)
    s.put(16,0,'splash',53,2.96,.073,.383)
    drift(s,24,moon,'shade',.902)
    s.line(24,'soft',glint,.675,-.124,gate=.912)
    s.line(24,'flair',glint,.342,.165,gate=.983,wet=1.517)
    s.line(24,'cello',"""
    G34~ D44 | C44~ A34 | E34 G34 | F#32 A32 D44 |
    G32 Bb32 D44 | Db44 Ab34 | A34 E34 | G34> -4
    """,.257,.317,gate=1.013)
    s.line(24,'vibes',"""
    D52 -4 Bb42 | A42 C52 E52 -2 | -4 E52 C52 | A44 -4 |
    G42 -2 D52 -2 | Db52 C52 Bb42 -2 | A42 C52 -2 G42 | E42 G42 -2 C52
    """,.207,-.41)
    strings(s,28,moon[4:],[.125,.137,.143,.135],False,True)
    hits(s,31,'shaker','----3257',[58,62,59],.141,-.431)
    hits(s,31,'conga','----3-65',[59,65],.216,.349)
    drift(s,32,port,'sun',1.045)
    s.line(32,'sax',sunrise,.433,-.029,gate=.952,wet=1.302,lag=.019)
    s.line(32,'vibes',sunrise,.264,.298,gate=.866)
    s.line(32,'violin',"""
    E54~ C54 | A44~ E44 | F43 A4 D54 | B43 G4 E44 |
    D54 Bb44 | C53 A4 G44 | A44~ F44 | G46> -2
    """,.198,-.431,gate=1.034)
    strings(s,32,port,[.137,.129,.144,.126,.172,.19,.136,.144],False)
    s.line(32,'trumpet',"""
    -4 F43 E4 | C#42 E42 A42 -2 | A43> -3 D42 | E43 G4 B42 -2 |
    G43 Bb4 D53 C5 | E44~ C42 E42 | C42 F42 A42 -2 | E44 -2 G4 A4
    """,.25,.372,gate=.93,wet=1.37)
    drift(s,40,sea[4:],'blue',.994)
    s.line(40,'sax',west.split('|',4)[4],.441,-.091,gate=.932,lag=.036)
    s.line(40,'soft',west.split('|',4)[4],.391,.223,gate=.864)
    s.line(40,'vibes',"""
    A42 C52 D52 -2 | Bb42 D52 G52 -2 | E53 C5 G42 E42 | A42 C52 D42 G42
    """,.268,.342)
    strings(s,40,sea[4:],[.142,.156,.17,.102],False)
    s.chord(43,0,'harp','F3 A3 D4 G4 C5',1.822,.218,-.295,strum=.05)
    return s

if __name__=='__main__':heat().render()
