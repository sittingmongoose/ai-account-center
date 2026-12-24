from foley import *

def hoarfrost(rng,d,n=93):
    x=allocate(d)
    y=capture(611277,2.553,6.412,1,715,12400)
    for _ in range(n):
        length=rng.uniform(.02,.176)
        start=rng.integers(0,len(y)-seconds(length))
        z=y[start:start+seconds(length)].copy()
        put(x,smooth(tape(z,rng.uniform(.83,1.34)),.007,.036),rng.uniform(0,d),rng.uniform(.112,.71))
    return normalize(x)

def ribbon():
    rng=np.random.default_rng(6934)
    def bed(name,x,f=.654,rms=.087):
        export('ribbon',name,overlap(x,f),True,rms)
    x=capture('wind%',13.13,16.831,1,74,2110)
    put(x,smooth(capture(483355,15.388,12.746,.88,82,470),1.687,1.755),1.27,.29)
    put(x,smooth(capture('tree_',.23,1.74,.384,212,2410),.37,.932),8.7,.126)
    bed('glacierCreak',x,.936,.082)
    d=15.721
    x=capture('wind%',1.851,d,1,404,7640)
    y=capture(702342,53.697,12.384,.941,443,2271)
    put(x,smooth(y,1.453,1.83),1.42,.426)
    x+=.195*hoarfrost(rng,d)
    bed('cableSing',x,.78,.072)
    d=17.254
    x=.671*hoarfrost(rng,d,348)
    x+=.577*grit(rng,d,2642,2519,12138,.019,.481)
    x+=1.168*capture('wind%',22.77,d,1,1082,11480)
    bed('spindriftIce',x,1.16,.063)
    d=8.861
    x=capture(702342,56.381,d,1,67,3890)
    put(x,capture(683807,.357,6.075,.707,285,1083),0,.357)
    for j in range(24):
        z=tape(hit('lightclunk1',.71,81,835),rng.uniform(.571,.932))
        v=rng.uniform(.096,.214)
        put(x,z,j*.362,v)
        put(x,tape(z,1.342),j*.362+.107,v*.368)
    bed('sheaves',x,.723,.082)
    x=capture(261222,9.687,5.441,.827,75,4700)
    y=capture(611277,18.151,6.272,1,123,9410)
    put(x,y,0,.709)
    z=strike('earth',43,.528)
    for p in [.1,.515,.958,1.375,1.941,2.157,2.645,3.461,4.1,4.312,5.677,5.836]:
        put(x,z,p,.72)
    bed('powderThump',x,.588,.099)
    x=capture(187681,.056,6.192,1.032,61,3150)
    y=capture(187681,.215,5.83,.917,55,415)
    put(x,y,0,.302)
    bed('rotor',x,.474,.095)
    x=allocate(2.113)
    put(x,smooth(capture(683807,5.714,1.065,1.218,107,3970),.031,.269),.003,.668)
    put(x,hit('clank1',.883,89,3210),.017,.457)
    put(x,hit('lightclunk1',.713,74,2700),.196,.358)
    put(x,hit('rattle1',1.307,148,3720),.137,.221)
    put(x,strike('glock',79,.928),.29,.313)
    put(x,modes([(785,.52),(1627,.315),(2513,.128),(4777,.07)],.46,1.68),.292,.63)
    put(x,modes([(588,.58),(1235,.243),(1897,.165)],.376,1.424),.633,.957)
    echo(x,[(.103,.167),(.185,.145),(.292,.129),(.497,.069)])
    export('ribbon','arrival',x,False,.081)

if __name__=='__main__':ribbon()
