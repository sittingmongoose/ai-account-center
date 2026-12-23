from studio import Song
from orchestra import harmony,strings,cascade,hits,ostinato

gold=harmony("""
A2 E3 C#4 E4 B4 | D2 A2 F#3 C#4 A4 | A2 E3 A3 C#4 E4 | E2 B2 G#3 B3 F#4 |
F#2 C#3 A3 C#4 E4 | D2 A2 E3 F#3 A3 | B2 F#3 A3 D4 F#4 | E2 B2 A3 B3 E4
""")
red=harmony("""
D2 A2 F#3 A3 E4 | E2 B2 G#3 B3 E4 | C#2 A2 E3 A3 C#4 | F#2 C#3 A3 C#4 E4 |
D2 A2 E3 F#3 A3 | A2 E3 B3 C#4 E4 | G2 D3 G3 B3 D4 | E2 B2 G#3 B3 F#4
""")
soar=harmony("""
A2 E3 B3 C#4 E4 | B2 F#3 B3 D#4 F#4 | D2 A2 F#3 A3 D4 | A2 E3 A3 C#4 E4 |
F#2 C#3 A3 E4 A4 | E2 B2 G#3 B3 E4 | D2 A2 F#3 A3 E4 | E2 B2 A3 D4 E4
""")
west=gold[:4]+harmony("""
D2 A2 F#3 A3 E4 | C#2 A2 E3 A3 C#4 | B2 F#3 A3 D4 F#4 | A2 E3 C#4 E4 A4
""")
call="""
E43! A4 B44~ C#43 B4 | A46~ F#43 E4 D42 | E43 A4 C#55~ B4 A42 | G#46> E44 -2 |
C#53! B4 A44 F#43 E4 | A46~ D43 E4 F#42 | B43 A4 F#44 E42 D42 | E47> -3 B3 C#4
"""
walls="""
D44 F#43 A4 B43 A4 | G#45 B4 E53~ B4 G#42 | A43 C#5 E54~ C#43 B4 | A46> F#44 -2 |
D43 E4 F#42~ A43 B4 D52 | C#55 B4 A44 E42 | G43 A4 B42~ D53 G5 F#52 | E57> -3 C#5 B4
"""
flight="""
A44! E55~ C#5 B42 | D#55 C#5 B43 A4 F#42 | A43 D5 F#54~ E53 D5 | C#56> A44 -2 |
E54! A55 G#5 F#52 | E54~ B43 G#4 E42 B42 | D55 C#5 A43 F#4 E42 | B46> -4 C#5 B4
"""
dust="""
A44~ F#43 A4 D53 C#5 | B43 A4 E44 E43 C#4 | D43~ E4 F#44 B43 G#4 | A48> -4
"""

def vista(s,b,bars,mood,power):
    for i,ch in enumerate(bars):
        k=b+i
        broad=mood in ['cloud','wings']
        pedal,base,lo,mid,hi=ch
        s.put(k,0,'cello',pedal+12,5.841,.312*power,.18,wet=1.27,rise=1.49,tilt=.16)
        s.put(k,0,'grand',pedal,3.385,.431*power,-.187,wet=1.408)
        s.put(k,.097,'grand',base,3.375,.372*power,-.152,wet=1.48)
        if broad:s.put(k,3,'bass2',base-12,1.831,.503*power)
        if mood=='dusk':
            s.put(k,1.5,'soft',hi,2.72,.305*power,.36,wet=1.484)
            cascade(s,k,3,'folk',[lo+12,mid+12,hi],.5,.281*power,.237,1.9)
            if i%2==0:s.put(k,4.5,'harp',base+12,1.923,.298*power,-.591)
        elif mood=='cloud':
            ostinato(s,k,'folk',ch,'1-2-343-42-3' if i%2==0 else '1-234-32-3-2',.312*power,.422,length=1.238)
            s.put(k,3,'soft',mid+12,1.95,.32*power,-.051)
            if i%2==0:s.put(k,0,'earth',50,1.866,.201*power,.017,wet=1.631)
            s.put(k,3,'mallet',55,.746,.156*power,-.285,wet=1.42)
        elif mood=='wings':
            ostinato(s,k,'grand',ch,'12-342-342-3' if i%2==0 else '1-23-43423-4',.326*power,-.467,length=1.376)
            cascade(s,k,2.966,'harp',[base,lo,mid,hi,mid+12,hi+12],.362,.352*power,.381,1.288)
            for t in [0,3]:
                s.put(k,t,'earth',50 if t==0 else 58,1.689,.339*power,.037,wet=1.53)
                s.put(k,t,'cspic',base,.816,.336*power,.396)
            if i in (0,4):s.put(k,0,'splash',50,3.759,.116*power,-.539,wet=1.618)
            if i%2==1:hits(s,k,'tom','---------345',[57,54,49],.198*power,.277)
        else:
            cascade(s,k,0,'harp',[base,lo,mid,hi],.684,.317*power,.471,1.596)
            s.put(k,3,'soft',hi,1.841,.318*power,-.175)
            s.put(k,4.5,'grand',mid,1.162,.209*power,-.213)

def stack():
    tempi=[
        91,94,96,93,95,96,93,90,
        96,97,98,96,98,101,98,94,
        99,101,102,99,102,101,96,92,
        94,96,97,93,94,92,87,82]
    s=Song('stack','The Long Way Home',tempi,meter=6,seed=735,room=(.069,2.712),wet=1.563)
    vista(s,0,gold,'dusk',1)
    s.line(0,'horn',call,.644,-.031,gate=1,wet=1.304)
    s.line(0,'grand',call,.35,.15,gate=.848,wet=1.322)
    s.line(0,'violin',"""
    C#46 E46 | F#46 A46 | A45 B4 C#56 | B46> G#44 -2 |
    A44 C#54 E54 | D55 A4 F#46 | D46~ F#46 | A46> B44 -2
    """,.218,-.467,gate=1.036,wet=1.492)
    s.line(0,'cello',"""
    C#46 B36 | A36~ D46 | C#46 A34 E32 | G#38> -4 |
    E46~ C#46 | D44 A34 F#34 | B34 D44 A34 | B36> -6
    """,.256,.389,gate=1.046)
    s.line(4,'oboe',"""
    -6 C#43 E4 F#42 | A45> -7 | -4 D43 F#4 B44 | G#46> -6
    """,.264,.348,wet=1.431)
    cascade(s,7,3,'harp','B2 E3 A3 B3 E4 F#4 A4 B4 E5',.311,.34,-.56,1.483)
    vista(s,8,red,'cloud',.96)
    s.line(8,'oboe',walls,.452,.063,gate=.982,wet=1.364)
    s.line(8,'viola',walls,.381,.292,offset=-12,gate=1.033)
    strings(s,8,red,[.185,.154,.178,.139,.184,.197,.204,.213],False,True)
    s.line(8,'horn',"""
    A34 D44 A34 | B36~ G#36 | E44 C#44 A34 | C#46> -6 |
    D46 F#46 | E46~ C#46 | D44 B34 G34 | B34 E46> -2
    """,.285,-.242,gate=1.003)
    s.line(8,'violin',"""
    -6 D54 A42 | B45 E5 G#54~ F#52 | E56 C#56 | A48> -4 |
    A44 D54 F#54 | E56 C#56 | B44~ G44 D54 | B46> E54 -2
    """,.263,-.542,gate=1.03)
    hits(s,15,'tom','------4--356',[57,61,53,52],.258,.272)
    s.put(15,3.46,'swell',57,3.783,.101,.391,wet=1.419)
    vista(s,16,soar,'wings',1.048)
    strings(s,16,soar,[.2,.224,.201,.184,.191,.206,.218,.196],False)
    s.line(16,'violin',flight,.621,-.216,gate=1.049,wet=1.092)
    s.line(16,'horn',flight,.527,.104,offset=-12,gate=.997,wet=1.211)
    s.line(16,'flair',"""
    C#55 B4 A44 E52 | F#54 D#54 B44 | D54 A54 F#54 | E58> -4 |
    C#54 E54 F#54 | G#54~ E54 B44 | A44 D54 F#54 | E58> -4
    """,.308,-.459,gate=.979,wet=1.397)
    s.line(16,'trumpet',"""
    E44 A44 C#54 | B46 F#46 | D54~ A44 F#44 | A46> -6 |
    A46~ C#54 A42 | B44 G#44 E44 | F#43 A4 B44 F#44 | E46> -6
    """,.238,.349,gate=.964,wet=1.485)
    s.line(16,'cello',"""
    E36 A36 | F#36 B36 | A36~ D46 | C#46 A36 |
    A34 C#44 E44 | B34~ E44 G#34 | A34 D44 F#44 | E48> -4
    """,.287,.49,gate=1.064)
    cascade(s,23,3.508,'harp','B5 A5 E5 D5 B4 A4 E4 B3 E3',.267,.371,-.528,1.445)
    vista(s,24,west,'return',.921)
    final='|'.join(call.split('|')[:4])+'|'+dust
    s.line(24,'grand',final,.642,.092,gate=.919,wet=1.312)
    s.line(24,'horn','|'.join(call.split('|')[:4]),.418,-.093,gate=.989,wet=1.291)
    s.line(24,'violin',"""
    C#54~ A44 E44 | F#44~ A44 D54 | E56~ A44 C#52 | B46> -6 |
    D56 A46 | C#54 B44 A44 | B46 D54 E52 | C#57> -5
    """,.303,-.49,gate=1.028)
    s.line(28,'fiddle',dust,.31,-.136,gate=1.031,wet=1.238)
    s.line(28,'cello',"""
    A36 D46 | C#44 G#34 E34 | B36 E32 B34 | A38> -4
    """,.354,.286,gate=1.043)
    s.line(28,'horn',"""
    F#46 D46 | E46 C#46 | F#46 E46 | A36> -6
    """,.279,.418,gate=.993)
    strings(s,24,west,[.16,.163,.184,.137,.166,.143,.167,.111],False,True)
    s.chord(30,3,'soft','E3 B3 G#4 B4',2.677,.309,-.223,strum=.032)
    s.chord(31,0,'harp','A2 E3 A3 C#4 E4 A4 B4 E5',3.26,.257,-.362,strum=.073)
    s.line(31,'soft','-6 A42 E42 B32',.287,.342,wet=1.687)
    return s

if __name__=='__main__':stack().render()
