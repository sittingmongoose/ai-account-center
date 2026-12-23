from studio import Song
from orchestra import harmony,strings,cascade,hits,ostinato

a=harmony("""
G2 D3 B3 G4 D5 | E2 B2 G3 D4 B4 | A2 E3 C4 G4 E5 | D2 A2 C4 F#4 D5 |
G2 D3 B3 G4 D5 | F#2 D3 A3 D4 A4 | C2 G3 B3 E4 G4 | D2 A3 C4 F#4 A4
""")
ap=a[:4]+harmony("""
B2 G3 B3 D4 G4 | C3 G3 C4 E4 G4 | D2 A3 C4 F#4 A4 | G2 D3 B3 D4 G4
""")
b=harmony("""
C3 G3 C4 E4 B4 | B2 D3 A3 D4 F#4 | A2 E3 G3 C4 E4 | D2 F#3 C4 D4 A4 |
G2 D3 B3 D4 G4 | E2 C3 G3 C4 G4 | A2 E3 A3 C4 E4 | D2 A3 C4 F#4 A4
""")
c=harmony("""
D3 A3 D4 F#4 A4 | F#2 D3 A3 D4 F#4 | G2 D3 B3 D4 B4 | A2 E3 C#4 E4 A4 |
B2 F#3 B3 D4 F#4 | E3 B3 D4 G4 B4 | A2 E3 G3 C#4 E4 | D3 A3 C4 D4 F#4
""")
d=harmony("""
C3 G3 C4 E4 B4 | G2 D3 B3 D4 G4 | E2 B2 G3 D4 B4 | B2 F#3 A3 D4 F#4 |
C3 G3 B3 E4 G4 | G2 D3 B3 D4 G4 | A2 E3 C4 E4 A4 | D3 A3 C4 F#4 A4
""")
e=harmony("""
E2 B2 G3 D4 G4 | B2 D3 A3 D4 F#4 | C3 G3 B3 E4 G4 | A2 E3 C4 E4 G4 |
D3 A3 C4 F#4 A4 | G2 D3 B3 D4 G4 | A2 E3 G3 C4 E4 | D3 A3 C4 D4 A4
""")
theme="""
D52! G53~ F#5 | E53> D5 B42 | A43 B4 C52 | D54> -2 |
G42 B42 D52 | F#54~ D52 | E53 D5 C5 B4 | A44> B4 C5
"""
lift="""
D52! G53~ F#5 | E53> D5 B42 | C53 E5 D52 | A44 B4 C5 |
D53~ B4 G42 | E52 D52 C52 | B43 A4 F#42 | G46>
"""
verse="""
E42 G42 C52 | B44~ D52 | E53 D5 C5 B4 | A44~ F#42 |
G43 A4 B4 D5 | C53 B4 G42 | A43 G4 E42 | D44> -2
"""
ridge="""
F#42! A42 D52 | F#54 E52 | D53 B4 G4 B4 | E54> A42 |
D53~ C#5 B42 | G42 B42 E52 | C#53~ B4 A4 G4 | F#44> D42
"""
soar="""
G54< E52 | D53 B4 G42 | B42 D52 G52 | A54!~ F#52 |
G53~ E5 D5 C5 | B44~ G42 | A42 C52 E52 | D54> -2
"""
turn="""
B44 D52 | F#54~ D52 | E54 G52 | C54~ A42 |
F#43 A4 C5 D5 | B43 D5 G52 | E52 D52 C52 | A44> -2
"""

def glide(s,start,score,force,style):
    for j,ch in enumerate(score):
        bar=start+j
        root=ch[0]
        s.put(bar,0,'low' if style in [1,2] else 'bass',root,1.63,force*.802,.09)
        if style in (3,4):
            s.put(bar,0,'cello',root+12,2.81,.212*force,.36,tilt=.18)
        if style!=4:
            for i in (1,2):
                g=force*(.228 if i==1 else .164)*(.725 if style==2 else 1)
                s.chord(bar,i,'pluck' if style!=2 else 'spic',ch[2:5],.49,g,-.49,strum=.006)
                if style==2:s.put(bar,i,'cspic',ch[1],.42,.22*force,.32)
                if style==1:s.put(bar,i,'bassoon',ch[2],.38,.189*force,.27)
        if style in (0,3):
            if j in (1,5,7):
                s.put(bar,2.5,'sleigh',56,.46,.039*force,.5,wet=1.45)
            if j in (0,4,6):s.put(bar,0,'sleigh',57+j%4,.47,.052*force,.46,wet=1.56)
        if style==0:
            cascade(s,bar,0,'harp',ch[1:],.5,.221*force,-.51)
        if style==1:
            ostinato(s,bar,'folk',ch,'12-34-' if j%2 else '1-2-32',.23*force,.27)
        elif style==2:
            s.put(bar,0,'kick',59,.73,.259*force)
            s.put(bar,1.5,'swish',59,.39,.119*force,.12)
            if j%4==3:
                s.put(bar,2,'cspic',ch[1],.45,.30*force,.46)
                s.put(bar,2.5,'cspic',ch[1]+12,.38,.29*force,.4)
        elif style==3:
            ostinato(s,bar,'grand',ch,'123432' if j%2==0 else '132342',.237*force,-.34,length=1.04)
            s.put(bar,0,'kick',58,.74,.248*force)
            if j in [0,4]:s.put(bar,0,'splash',55,2.51,.118*force,.44)
        elif style==4:
            ostinato(s,bar,'harp',ch,'1234-3' if j%2 else '1-234-',.405*force,-.38,length=1.42)
            s.put(bar,1.5,'soft',ch[-1],1.43,.276*force,.29)

def ribbon():
    tempi=[
        107,109,110,105,108,110,107,103,109,111,112,109,111,107,103,98,
        103,105,108,106,107,109,105,103,111,113,114,112,114,112,108,102,
        105,108,110,111,109,108,106,101,97,100,101,104,105,107,108,101,
        108,111,113,112,112,113,111,107,113,115,116,112,111,107,103,96,
        103,102,104,101,100,97,93,101]
    s=Song('ribbon','A Postcard from the Snow',tempi,3,seed=581,room=(.044,2.23),wet=1.43)
    glide(s,0,a,1,0)
    s.line(0,'flair',theme,.804,-.04,gate=.99,wet=1.27)
    s.line(0,'grand',theme,.401,.08,gate=.822)
    s.line(0,'glock',"""
    D52 G52 -2 | E52 -4 | -6 | -2 D52 A42 |
    G42 B42 -2 | -4 D52 | E52 -4 | A42 -4
    """,.105,.44,offset=12,wet=1.56)
    s.line(0,'cello',"""
    G33 D3 B32 | G34 E32 | E34 G32 | F#34 D32 |
    B34 G32 | A34 D32 | C44 B32 | A34 C42
    """,.26,.33,gate=1.02)
    s.line(0,'violin',"""
    B44 D52 | B44~ G42 | E44~ G42 | F#43 G4 A42 |
    B46 | A46 | G46 | F#44> -2
    """,.208,-.45,gate=1.01)
    glide(s,8,ap,1.02,1)
    s.line(8,'oboe',lift,.487,.058,gate=.995,wet=1.43)
    s.line(8,'violin',lift,.321,-.32,gate=1.035)
    s.line(8,'flute',"""
    -4 D52 | B44~ D52 | E54~ G52 | F#52 E52 D52 |
    -4 B42 | G54~ E52 | D54~ A42 | B44> -2
    """,.369,.33)
    strings(s,8,ap,.179,False)
    cascade(s,15,1,'harp','D4 G4 B4 D5',.42,.43)
    glide(s,16,b,.88,4)
    s.line(16,'reed',verse,.721,.07,gate=.983)
    s.line(16,'viola',verse,.292,-.31,offset=-12,gate=1.04)
    s.line(16,'flair',"""
    -6 | -3 F#5 G5 A5 | G56> | -2 C52 A42 |
    B44 D52 | E56> | -2 G4 A4 C52 | A43> -3
    """,.34,-.21,wet=1.46)
    strings(s,16,b,.136,False,True)
    glide(s,24,c,1.056,2)
    s.line(24,'horn',ridge,.593,.13,gate=.976,offset=-12,wet=1.47)
    s.line(24,'reed',ridge,.477,-.23,gate=.936)
    s.line(24,'bassoon',"""
    D32 D42* A32* | F#34 A32 | B32* A32* G32* | C#44 A32 |
    F#32* B32* D42* | B34~ G32 | A32 C#42 E42 | D44> -2
    """,.346,.38)
    s.line(24,'flute',"""
    -6 | -2 A52 F#52 | D54 B42 | C#53 D5 E52 |
    F#54> -2 | -4 G52 | E54 G52 | A54> -2
    """,.378,-.39)
    s.line(24,'violin',"""
    -6 | A44 D52 | B46 | E54~ C#52 |
    D56 | -6 | -6 | -6
    """,.173,-.53,gate=1,wet=1.35)
    strings(s,28,c[4:],[.157,.185,.204,.237],True)
    cascade(s,31,1.38,'harp','D3 A3 C4 D4 F#4 A4 D5',.227,.372)
    s.put(31,1,'splash',54,2.85,.098,.41)
    glide(s,32,d,1.128,3)
    strings(s,32,d,.229,False)
    s.line(32,'violin',soar,.624,-.225,gate=1.043,wet=1.195)
    s.line(32,'flair',soar,.425,.078,gate=.988)
    s.line(32,'horn',"""
    E44 G42 | B44~ G42 | G44 B42 | D54> D42 |
    E43 G4 A4 E4 | G44~ D42 | E42 G42 C52 | A44> -2
    """,.403,.41,gate=1.0)
    s.line(32,'harp',"""
    E53 G5 B52 | G56 | -6 | F#53 D5 A42 |
    E52 G52 C52 | B44 D52 | E54> -2 | -2 F#5 E5 D5 C5
    """,.317,-.54)
    glide(s,40,e,.9,4)
    s.line(40,'soft',turn,.928,-.114,gate=.982)
    s.line(40,'fiddle',turn,.264,.19,gate=1.03)
    s.line(40,'cello',"""
    G34~ B32 | D44~ B32 | C46 | E44~ C42 |
    A34 F#32 | G36 | C44~ A32 | D44> -2
    """,.438,.32,gate=1.04)
    strings(s,44,e[4:],.185,False)
    cascade(s,47,0,'harp','D3 A3 C4 D4 F#4 A4 C5 D5 F#5 A5',.294,.47)
    glide(s,48,a,1.05,3)
    s.line(48,'violin',theme,.593,-.32,gate=1.048)
    s.line(48,'flair',theme,.527,.086,gate=.98)
    s.line(48,'horn',theme,.301,.31,offset=-12,gate=.974)
    strings(s,48,a,.172,False)
    s.line(48,'oboe',"""
    B44 D52 | G43 B4 D52 | E54~ G52 | F#52 D52 A42 |
    B44~ G42 | A44 D52 | C53 B4 G4 E4 | F#44> A42
    """,.288,.41,gate=1)
    glide(s,56,ap,1.12,0)
    s.line(56,'violin',lift,.559,-.289,gate=1.045)
    s.line(56,'flute',lift,.603,.048,gate=.986)
    s.line(56,'grand',lift,.454,.23,gate=.927)
    s.line(56,'glock',"""
    D52 G52 -2 | E52 -4 | C52 -4 | A42 -4 |
    D52 -4 | E52 D52 C52 | B42 -4 | G44 -2
    """,.096,.52,offset=12,wet=1.64)
    strings(s,56,ap,.20)
    s.line(56,'horn',"""
    B44 G42 | G44~ D42 | E44 G42 | F#44~ D42 |
    G44 B42 | C54~ G42 | A44~ F#42 | G44> -2
    """,.302,.354,gate=1)
    s.put(56,0,'splash',54,2.8,.105,.42)
    coda=b[:4]+ap[4:]
    glide(s,64,coda,.811,4)
    s.line(64,'reed',"""
    G44 C52 | B42 D52 F#52 | E53 D5 C5 B4 | A44~ F#42 |
    G42 B42 D52 | E54~ C52 | A42 B42 F#42 | G44> -2
    """,.59,.066,gate=.997)
    s.line(64,'flair',"""
    -4 E52 | D54~ B42 | C54~ E52 | F#54> -2 |
    D52 G53~ F#5 | E53 D5 C52 | B43 A4 F#42 | G44> A4 B4
    """,.423,-.268,gate=.956)
    strings(s,64,coda,.139,False)
    s.put(71,0,'glock','G5',1.75,.127,.46)
    cascade(s,71,1,'harp','D3 G3 B3 D4 G4 B4',.326,.366)
    return s

if __name__=='__main__':ribbon().render()
