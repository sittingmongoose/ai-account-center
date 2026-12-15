# Building a tabletop game for the Duo

**Field guide · 15 December 2026.** For game designers, artists and engineers building a single-player scene across a folded display. The examples come from testing AAC Landscapes on one Duo. Start with the playable miniature below. Use the geometry section to set the scale and the eight scene examples to diagnose movement that breaks the illusion.

Use **measured** for a physical observation, **rendered** for a controlled image or depth test, and **trial** for choices that still need a viewer. Keep the counterexamples. A beautiful frame from the center seat can hide an impossible side view.

## Start with a playable miniature

Build the first level with a floor, a block with a visible side, a ring behind it and a ramp spanning the fold. Make the player move a token up the ramp, behind the block and back through the ring. Give it a contact shadow and a visible landing. Test a lean, a tap and a close-up before investing in art.

1. **Establish the table.** Show where the ground touches the glass. A familiar object, a cast shadow, an edge and a reflection can all establish scale. Give the player something stable to compare against.
2. **Choose a near, middle and far object.** Stage a partial overlap from the starting seat. A small lean should reveal an identifiable slice of the hidden object. Leave enough space for the reveal in both directions. Keep the playable route readable when the player sits still.
3. **Give the silhouette a job.** A wheel can pass in front of a rail. A boat can disappear behind a pier. A balloon can emerge from behind an arch. The overlap needs a reason and an exit. A distant sky sliding past a near tower is a weak substitute for a visible side face.
4. **Plan the edges.** An object in front of the glass can obscure a virtual rim. The physical display still ends at its outer edge. Reserve space for the object's whole path, including hands, exhaust, shadow and the leans that reveal its sides.
5. **Design for two open eyes.** Both eyes see the same displayed image. A tracked point of view supplies perspective, motion parallax and the reveal of hidden surfaces. The panels cannot send independent views to the eyes. Judge apparent height, solidity and comfort separately with a viewer.

## Geometry to agree on before making assets

Use millimeters for display and eye calibration. Convert the game world once at the scene boundary. In the unfolded screen coordinates, record the actual crease, visible panel sizes, orientation and any hidden rows separately from render resolution.

| Quantity | Convention in the AAC prototype |
| --- | --- |
| Origin | Center of the intersection of the two ideal glass planes |
| X | Right along the crease from the seated player's viewpoint |
| Y | Perpendicular to the lower glass, toward the viewer |
| Z | From the crease toward the player along the lower pane |
| Opening A | 90° puts the back upright. 180° lays it flat. Keep the reported hinge and fitted optical opening as separate fields. |
| Eye E | A point in these same axes. The camera lens on the device is offset from the fold. Transform eye positions into the lower pane's coordinate system. |
| Reference seat | A stable design viewpoint for composition. The live eye updates projection. Using each head sample to re-stage the set makes it follow the player. |

For a rigid, ideal fold let θ = A − 90°. The floor normal is (0, 1, 0). The upper pane rises along (0, cos θ, −sin θ) and its normal toward the viewer is (0, sin θ, cos θ). Use radians for trigonometry in code.

A point P has signed height Y above the floor and signed distance Y sin θ + Z cos θ in front of the back pane. A tall mesh with a deeply recessed Z can sit behind the back glass. Measure the **base, middle and top** against the pane each ray actually hits. A head may be above one plane and behind the other.

For an ideal plane through O with normal N, intersect the eye ray with the glass using

```text
D = P − E
t = dot(N, O − E) / dot(N, D)
G = E + t D
```

Reject near-parallel rays and intersections behind the eye. Enforce each pane's finite rectangle and use the first valid surface seen by the eye. For an object between eye and glass, t exceeds one. A useful independent check is to reproject the rendered point through G and measure how far the ray misses P.

**Use the same eye, pose timestamp, animation state and scale for both views.** Construct one asymmetric frustum per physical rectangle from its corners. Independent look-at cameras, separate per-pane billboards and rotating the game to follow the viewer can create a kink at the hinge. Apply the same curved-strip mapping to color, depth-dependent effects and the inverse touch ray. A hidden strip, a curved strip and a lens region are three different things.

**Trial for a detached object.** To change its apparent relief while preserving its reference-seat center, move its center P toward reference eye E by a fraction f of E − P. With unit normal N and desired signed distance h, f = (h − dot(N, P − O)) / dot(N, E − P). Scale its linear dimensions by 1 − f to keep its reference angular size. Reject invalid, behind-eye or excessive changes. A building with a fixed foundation needs a different constraint. Keep its feet planted, reshape or reposition its upper mass, and carry every dependent effect with it. Never repeat this adjustment on every live eye update.

## How to test a fold

**Target range.** Exercise reported openings from 110° through 140°, including intermediate values and a continuous sweep. Pair the tighter fold with a lower seat and the wider fold with a higher one. Also cross those pairings. A real player can lean down at a wide opening or sit tall at a tight one. Detecting an angle does not measure eye height.

- Test centered, left, right, high, low, near and far. Keep the reference seat fixed through each lean. Check the path into and out of close-up at intermediate frames.
- Freeze the game clock and change only the eye. Then freeze the eye and move the world. Repeat with both live. When everything moves at once it is hard to attribute swimming to the camera, the shader or the rig.
- Draw thin rods through both panes and fit each half separately. Measure the angle between halves, their extrapolated separation at the seam and the residual through the curved strip. Compare raw angle, calibrated angle and independent optical fit with the same mount.
- Put a temporary opaque surface at glass depth, then move it in known millimeter steps. Check what remains in front. Transparent effects, late overlays and custom depth writes can fool this test. Confirm with projected geometry and measured motion.
- Recheck gameplay against the frame that was actually presented. Test taps at borders, overlapping labels, a moving object and the hinge. Include pages with missing data. A visible object that selects its neighbor breaks the illusion.

## What the physical rig has taught us

**Measured on one unit.** The portrait surface used by the test is 110.93 × 157.72 mm. The current bend model allocates 3.1 mm on each side of the fold. These are prototype inputs. Preserve device and orientation calibration when porting the technique.

| Reported hinge | Optical observation | Evidence and interpretation |
| --- | --- | --- |
| 111.82° | about 108.7° | All 40 markers in two captures. Existing correction gave 110.18°. |
| 112.77° | about 111.13° | Previous physical fit near the upright end |
| 124.93° | about 121.71° | Previous physical fit at an intermediate angle |
| 127.71° | about 126.03° | Two grid photos after remounting the camera. Existing correction gave 124.49°. |
| 133.99° | about 130.2° | Three new grid photos. The production correction gives 130.77°. The straight-line test below favors keeping that correction at this seat. |
| 134.98° | about 131.17° | After the camera mount moved, all 40 marks gave a new fit. The production correction gives 131.76°. |
| 143.41° | about 139.6° | All 40 markers in two captures. Existing correction gave 140.19°. |

The mounted lens at the 133.99° setting was about 12 mm right of center, 246 mm above the lower pane and 190 mm toward the viewer, about 311 mm in a straight line from the crease center. The fit repeated closely across three stills. Repeatability does not bound systematic lens or display error.

**Measured with 11 rods at the 133.99° setting.** With the mount fixed and the four corner patches registered, the median absolute kink across the rods was 0.35° using the raw hinge, 0.13° using the grid fit and 0.05–0.10° using the existing correction. The two calibrated choices were close on seam position. A grid estimate alone is a poor reason to retune the display. These angles describe rendered line continuity in a stationary camera image. They do not measure how solid the game feels to a person.

**A second mount at a reported 127.71°.** Two 40-marker fits gave 126.02° and 126.04°. The lens was about 15 mm to the right, 247 mm above the base and 182 mm toward the viewer from the crease. Eleven straight rods crossing the hinge had a median kink of 0.32° with the existing 124.49° estimate. It fell to 0.08–0.09° at 126.02° and about 0.05° at 126.3–126.45°. A single sensor correction would improve one seat and worsen another. Verify with an independent pattern and record which way the hinge was moving when set. We have not established the cause of the discrepancy.

**Fit the base separately at every opening.** A cable, case or kickstand can lift the near edge. During the first adjustment our lens stayed 311 mm from the crease while its viewing angle changed from 52.24° to 53.39°. Relative to the glass, the lens moved about 4 mm higher and 5 mm nearer the fold. A rigid tilt of the entire device preserves the angle between panes. It changes the viewing ray and the physical direction of gravity relative to the game board. Register a still view again after any adjustment. Games with falling or rolling objects should explicitly choose whether gravity follows the lower glass or the room. Keep that choice separate from camera projection.

**Test both kinds of tilt.** If you rotate the viewer and device together in a test, their relative position stays the same. Also keep the viewer stationary and tip only the device around the hinge. The second test should change the eye coordinates. In the three measured setups, just one degree changed the relative position by about 5 mm. Verify both camera mounts and several head poses.

**At the tight fold**, the median bend in the same 11 rods was 0.62° with the raw sensor reading, 0.17° with the current correction and 0.12–0.13° using the grid. The two calibrated choices differed on line placement. The current correction gave the smaller mismatch at the join, about 0.06 camera pixels versus 0.24–0.26. Keep separate scores for matching the slope and matching the endpoints.

**At the wide fold**, the raw reading gave 0.33° of bend. Two photos with the current correction gave 0.08° and 0.12°, around the same as the grid setting's 0.10°. The measured effective angles spanned 108.7° to 139.6°. The mounted camera stayed relatively high. Also test a person sitting low at the tight setting.

**The inner camera remains part of the display.** The owner identified the small circular reflection as the under-display camera region. In this orientation the model puts the lens about 48.35 mm left of center and 33.5 mm up the back pane. One corner of grid marker 10 overlapped it. The first detector found 39 of 40 markers, and a second detector recovered the last one from the same image. Including it changed the fit by 0.031° and the estimated lens position by about 0.05 mm. Keep tiny critical text and unique alignment marks clear where practical, support redundant points and rotate the region with the device. Keep rendering the scene underneath.

### Measure where the image moves

For a stationary point and a sideways eye translation, let D be the eye's perpendicular distance to the pane, h the point's signed distance from it, ΔE the sideways eye motion and ΔG the sideways shift on the glass. Use the same length unit throughout. In this special case the ray equation above reduces to

```text
ΔG = −ΔE h / (D − h)
h  = −D ΔG / (ΔE − ΔG)
```

The sign is useful. Features on the glass stay put. Closer features move against the eye, and deeper ones move with it. A fixed camera can check this by photographing two rendered eye positions. Register each pane against fixed marks, undo camera perspective, and match the same physical feature in both photographs. Exclude the curved fold, glare, moving reflections, smoke, repeated patterns and unmatched details. A moving observer sees the glass from a changing angle as well. The fixed camera only tests the displayed motion.

### Worked example for a game piece

Draw the side profile of a token with its foot 44 mm forward of the crease. For this example use the flat parts of the two panels, a 125° opening and an eye 246 mm above the floor and 190 mm forward of the crease. All three points lie on the centerline before the player leans.

| Point on the token | Where the ray meets the ideal floor, measured from the crease | Effect of a 48 mm rightward lean |
| --- | --- | --- |
| Foot on the glass | 44.0 mm | Stays put |
| Top of a 30 mm piece | 23.7 mm | Shifts 6.7 mm to the left |
| Tip of a 56 mm flag | 1.0 mm | The tip is already inside the danger zone at the center seat |

A 6 mm hidden strip reserves 3 mm on the floor side. Even the ideal flat model puts the flag inside that reserve. The centerline crosses the 3 mm threshold at a height of about 53.9 mm. The actual bend, the size of the flag and a lower player can all make the usable height smaller. Keep the gameplay symbol lower on the pole, move the whole piece forward, or stage the flag well onto the back pane. Sweep the entire transition with the curved model before selecting a layout.

The token shows why a larger parallax setting can be counterproductive. Its base is a reference the player can trust. Its top already moves almost 7 mm during an ordinary lean. If the base moves too, first check the camera and the attachment to the board.

### Read the evidence on the glass

**Mounted capture at 133.99°.** The inner lens model predicted the circular reflection's center to within about one camera pixel. Each world was photographed at the reference eye and at 34 mm either side of it with the scene clock held. In the original Canyon view the near balloon showed roughly 18–22 mm of forward relief against a background around 32 mm behind the pane. At the same seat much of the Alpine lake and Kyoto paving stayed within a few millimeters of the lower surface. A motion cue needs a second, visible layer to work against.

**Keep the reference shot fixed when comparing depths.** In the first Crater Cove test the matched summit features sat roughly 4 mm behind the upper pane. Three trials moved them to about 6, 12 and 19 mm in front. The dial stayed near 20 mm. The strongest trial put summit and dial at almost the same depth. Preserving the space between them is a separate design constraint from bringing the summit forward.

**After a bump, refit the camera and the hinge separately.** The remounted lens had moved about 52 mm. A fresh 40-point fit put it 8 mm right of center, 228 mm up and 134 mm toward the viewer. The median reprojection error was 0.71 camera pixels. We locked the animation clock in each of the eight scenes and took three photographs, rendering the reference eye and views 29 mm to either side. Register both panes in every image. Check the corners first. Among matched features in those stationary patches, the 95th percentile of absolute apparent depth was below 0.09 mm in each scene. That measures registration noise. It puts no bound on systematic errors such as a wrong lens model.

**Look for separate layers.** In the remounted Harbor photographs, tracked features in the central upper pane had a median apparent depth about 21 mm behind the glass. Those on the lower pane were about 21 mm in front. Use a railing, boat or other identifiable landmark to check the ordering. A single number for the whole display can hide almost all the relief.

**Simulated seats.** At the lower 110° seat, the original near balloon's center was over 50 mm behind the back pane. Its image was about half as wide as at 134°. The 134° capture alone would have missed this. Test both the expected fold and height pairings and their opposites. A game should still work when the player changes chairs.

**Check separation at both ends of the fold range.** With the new Crater Cove and the same 68 mm synthetic sweep, the mounted camera gave these medians. Each film feature was matched forward and backward. The samples include background. Use the separation between groups and treat submillimeter differences as uncertain.

| Reported hinge | Fixed corner marks | Vent region | Lava below vent | Near side of dial |
| --- | ---: | ---: | ---: | ---: |
| 111.82° | 0 mm | 7.7 mm | 5.5 mm | 20.0 mm |
| 143.41° | 0 mm | 7.5 mm | 4.5 mm | 20.3 mm |

The first three columns of measurements refer to the glass each feature occupies. The final column is above the lower glass. As a second check, the near Canyon balloon's region measured about 19 and 20 mm in front of the upper glass. The photographs support the depth ordering. They cannot tell us whether a viewer sees a convincing miniature or feels movement in the background.

**Measure the part the player reads.** In another session at a 125° optical opening we alternated two virtual eyes 58 mm apart while the model held still. A strip of wheat near the player suggested about 2 mm of height above the lower glass. Across the silo bodies, 5–10 mm from the crease, the median was 18.9 mm. The near side of the Cove dial measured about 21.5 mm. Measuring the whole lower half would mostly describe the field or the water. Mark the base, the readable face and the top of the same piece before changing its height.

### What changed in the eight levels

The first check for a game object is whether a frozen world really stays frozen. Hold simulation time and controls fixed, vary the tracking input, then compare the object's world transform, support, shadow, reflection and hit shape. Inspect uniforms too. A vertex shader can move a building even if its scene transform is unchanged.

| Level | Failure mode | Design response and evidence |
| --- | --- | --- |
| Crater Cove | At the mounted seat, the peak read as scenery behind the upper pane. Moving it too far forward put it in the same layer as the dial. | Keep the waterline fixed and carry the lava, vent, light and plume with the upper rock. After the change, matched summit features measured about 7 mm forward, with the dial still around 20 mm. A high eye at a tight fold exposed a second problem where rear rock covered the vent. Limit that face's slope as well. |
| Lighthouse | A single strong incline made the lamp lean into the player. The raised day dial can obscure the lantern. | Use the seat and opening to choose a pitch, then fit the lamp and the top of the dial together. At the mounted seat the revised lamp measured about 23 mm forward. Inspect the keeper's gallery, light beam, door and footing as one assembly. |
| Prairie | The upper funnel moved across the storm sky while the player leaned. | Keep the funnel in contact with the ground and fit the head nearer the upper glass. In one simulated 150 mm lateral sweep at the mounted seat the head moved about 0.2 mm on the pane, down from 2.2 mm. Give nearer wheat and debris the larger motions. |
| Canyon | A balloon that emerged at one seat receded and shrank at another. | Pick the position along a ray from the reference seat and test the entire moving silhouette. Across eight simulated postures the nearer balloon was about 17–19 mm wide. Check the basket, suspension lines, burner and shadow throughout flight. |
| Kyoto | The skyline fit used the live eye. Leaning between two heights at a high seat and 110° shifted the pagoda tip by about 14 mm in the world. | Fit the distant street once for a seat and its expected range of leans. The same test then gave zero world displacement. Save room above a finial without compressing the buildings so far that the street looks flat. |
| Harbor | Facing a sign toward the current eye reversed it when the player leaned across the end of a berth. | Fit the sign to the reference seat in local coordinates. In a simulated sweep of six postures and 24 headings, all 7,776 sign-center taps reached their displayed rows and none of the signs reversed during a lean. |
| Alpine | The ice crest leaned across the neighboring readings. Removing the inclination entirely lost the side face. | In the fitted view keep the sideways offset under 4 mm on the highest crest. Incline along the light ray to retain shadow contact. Use the same transform for the data trace, captions, picked mesh and inverse-transformed eye. |
| Skyline | Shifting the whole block away from the player made the ground anchors move across the glass. | Keep the doorsteps on the flat floor beyond the bend. Change the tower profile progressively with the opening. Follow that change in the leader lines and transform the facade normals and view directions correctly. The first whole-block trial failed the stationary-foot test and was discarded. |

**Give data and decoration different jobs.** In a game the player can accept a distant, softly painted skyline. A ledge, door, enemy, moving platform or collectible needs a definite front face and a reachable depth. Give objects that matter a consistent size, silhouette and contact cue across camera distances. Check both landing and takeoff. During a camera cut, hold the previous composite through a redirect so a level that has already faded cannot reappear at full strength.

### Five checks to run before an art pass

1. **Protect the playing space.** Subtract the actual controls, captions, safe insets and hidden hinge rows from the usable surface. At 890 layout pixels across 157.72 mm, a 104-pixel header occupies about 18.43 mm. Our original 9.5 mm allowance let the top of a pagoda pass behind navigation. Check corners and moving tips as well as centers.
2. **Distinguish the physical edge from its projection.** A 6 mm hidden strip takes 3 mm from each pane. The optical boundary of the curved section can change with the live eye. Use the physical half-gap plus the bend extension for placement. Save the changing projection for drawing and input. The lighthouse passed a visibility test while its scale was still changing slightly during a lean. Comparing the world matrix with a fixed simulation clock caught the difference.
3. **Turn a reading past the player.** Test fractional degrees on both sides of 90° and 270°. A binary decision about the side facing the viewer flipped one Harbor label between 90° and 90.0073°. A two-way sign can trade space between opposing prints over a short arc. Verify both prints pick the same object. A useful alternative for a game is a symbol that reads from either direction with a separate caption on selection.
4. **Keep identity separate from shading.** A tower face remains the same face after a shear. A corrected lighting normal can cross the threshold used to identify it. The elevator lights in Skyline vanished this way. Classify the original surface, then transform its normal for lighting. Check surface attachments, animated windows and collision planes as well as the silhouette.
5. **Start without a camera.** Start at the intended reference height and distance, with a separate offset for looking around. Our first manual preview framed a different level until a real pose arrived. Compare the preview with an explicit reference seat, then try permission delay, first detection, loss, reacquisition and recentering during an action.

### Hold the right thing still

**Trial.** Picture a player looking at a lighthouse. A moving view can show the far side of the lantern room. If the whole tower slides to and fro, the player has to chase it. Choose a specific point on the thing the player is looking at. In a tower level, the lamp or roof often works better than the foundation. In the city, stabilizing a spot near the street left the roof moving almost as much as the free sweep.

1. Keep a plain tracked view available as the reference. Use motion the player can start, adjust and stop. Respect Reduce Motion. Let a real lean interrupt artificial movement.
2. Compute a single synthetic eye displacement in millimeters. Render the actual geometry from that eye on both panes. Recompute visibility, reflections and overlap so the player can peek behind the subject.
3. Cancel only the displacement the synthetic movement causes at the chosen depth. On a flat pane the correction is the opposite of the point travel in the formula above. The curved section needs the local height of the glass. Use the same shift in physical units on both panes, converted by each pane’s projection width. Refresh the inverse used for taps.
4. Save an aimed point in the object's own coordinates. Follow its support when the player turns the miniature. Let a moving boat keep sailing and a swinging lantern keep swinging. Apply the correction after the pose for this frame has been set.
5. Hold the displayed pose from finger down through the hit test. Return gently before changing the target. A subsequent tap must still hit the frontmost visible reading. A moving silhouette can hide a previous selection even when its projected center is perfectly stable.

**Projection check.** At a fixed animation instant, a ±12 mm virtual eye sweep moved the middle Skyline roof 2.28 mm across the glass in one seated setup. With that roof as the reference, residual movement was below 0.01 mm. A wider test covered eight worlds, eight seats, three real eye offsets and six artificial offsets. Hold still, lean, then tap are three separate checks. This tests the math. A viewer still has to judge depth, effort, comfort and readability.

### When the sky slips behind a steady tower

**The first two-eye trial.** The player could not tell which lighthouse felt more solid. He could see the background jumping and felt that tracking had become less steady. That is a failed depth comparison. Count how much the background travels as well as how tightly the lamp stays pinned.

**What we could reproduce.** In a controlled replay at a 124.3° optical opening, a ±6 mm synthetic eye sweep at 0.5 Hz kept the lamp nearly motionless and swept the sky across about 47 display pixels. A 2.05 mm lean that interrupted the sweep moved the sky by about 27 pixels. With ±0.5 mm travel those figures fell to about 4 and 5 pixels. Changing the reference mid-sweep could also shift the sky in one frame. Keep the selected depth until the offset has eased away. Interrupt the return with a missed frame and a long pause. In one test a 680 ms pause erased nearly 20 mm of unfinished movement between two displayed frames. Resume from the last displayed position and focus, then finish the return. The original session logged aggregate timing only. These replays identify failure modes. They cannot identify one particular jump in that session.

**Measured on the glass.** For the second trial we froze the world clock, disabled live tracking, and filmed just the test display from a fixed seat. We tracked the star field, sea horizon and lamp against four stationary corner markers. Each four-second run contained 117 images, about 30 per second with one gap. At a steady viewpoint, the largest consecutive horizontal step for those three features was 0.11 camera pixel or less. With Anchor at 0.5 Hz and ±6 mm the lamp barely moved, yet the stars traveled 22.8 camera pixels and the horizon 21.4. At ±0.5 mm they traveled 1.8 and 1.7. These are peak-to-peak distances from a fitted sinusoid. Camera pixels depend on the mount and must be compared within a session. A smaller sweep leaves much less motion to compete with the foreground. A live tracking glitch or a very brief display glitch could still escape this test.

**Repeat after moving the camera.** At a second mounting angle of 125°, the same ±6 mm sweep moved the stars 23.7 camera pixels and the lamp 0.52. Reducing the sweep to ±0.5 mm brought those figures down to 1.93 and 0.05. Without a sweep, the largest star step was 0.082. A player can see the background move even when the central object looks perfectly steady. Measure both. A fixed camera can show slip and how far things move. Only the player can judge whether the illusion feels solid with both eyes open.

**Use the result when designing a level.** Leave head tracking in charge of the view. A character can duck under a lintel, cross in front of the rear wall and displace the water when it lands. Stage each event where a player sitting still can see which surface hides which other surface. Keep the camera still for this test. If the actor, its shadow and the impact are three unrelated loops, the player loses the evidence that they occupy one space.

**Practical default.** Start with a steady, head-coupled view. Offer a brief, small movement as a comparison. Let people try it while reading a label, then while reaching across the hinge. If the world moves more than the object feels raised, the cue is costing attention. The gentler setting still needs a two-eye verdict.

**When tracking returns.** A noisy first camera reading after a pause can look like a sudden lean. Keep the last presented eye while looking for agreement from the next reading, then blend back to the measured position. Test a real move during the gap as well as a single outlier. In a replay at 30 and 60 camera frames per second, a 22 mm error on the first frame after a 200 ms gap no longer kicked the view.

**When the player taps.** A four-millimeter sideways lean was enough to miss a clock reading when the renderer tested a tap against a newer frame. Record which image reached the screen and when. At finger down, retain that image’s camera, crease geometry, object transforms, selectable instances and visibility until release. Test long presses, changing resolution, the transition into a close-up and the moment a caption turns edge-on. Clear the old hit when a new level or dataset replaces the old one.

**When combining frames.** A painted sky can fill pixels whose depth buffer still contains its clear value. Reconstruct the viewing ray and apply the sky shader’s own projection to match those pixels with the prior image. A lighthouse horizon depends on the camera relative to the water. In a harbor, the panorama can sit on a plane behind the quay. A storm panorama may also turn with a storm summit. In Prairie, matching only the plane left a 1.28 pixel error after a 1 mm lean. Match the bearing and elevation of the summit in each frame, including the change in horizontal scale with elevation. Verify the sky and solid geometry separately, including the first frame after a cut and transparent particles crossing the horizon.

### Make the miniature feel occupied

Give a moving object a cause, a response and a visible consequence. Animate the response at its own speed. A storm can bend the wheat before a roof vibrates, break a bale free, then let the fence recoil after impact. A tug's propeller, wake, pitch, hull reflection and dock shadow should tell the same story. Hold a wide view long enough to see the chain, then check it from the side with the sound off. Keep the player's intended action legible in the busiest moment.

Keep a single simulation clock for each place. Freeze it to inspect the relation between a wheel, a puddle and a spray sheet. A sound can persist while airborne water is still visible. If a player joins during a looping motor or a departing train, begin at its current sample position. Never replay a missed impact. A menu change, pause or second selection must cancel queued strikes from a gesture that is no longer on screen.

**Test the whole path, including later laps.** On a tight fold a hawk flew past a balloon safely on its first 66-second circuit. Just over four minutes into the flight, the swinging basket crossed its body. The two animations had different periods. Fit the flight to the basket after placing it for the seat. Sweep the extended wings through each bank, then advance the balloon independently and repeat. Test an open wing against other birds even when their bodies look well separated.

**Keep the scenery that frames the action.** A tram’s swept volume ends at its stations. Project each tree onto the track, reject trees beyond the cabin’s reach at either end, then check branches against the underside of the moving car. Allow for sway, the spread of snow and the actual mesh height. The first pass shortened eight spruces. Only three of the 243 trees needed trimming. Repeat with the car parked at each station, since a parked pose may be a player's first view.

**Let the ground decide when an event happens.** The corner of a rotating leaf can touch wet stone well before its center does. Use the lowest point of the tilted blade for contact, ease the reflected shape into the landing and start the ripple at the same spot. For a ray swimming over sand, test its shadow against the triangles that actually draw the sand. Evaluate points inside the projected triangles as well as the tips. The silhouette can disappear along a ridge even when every vertex passes.

**Compose for recognition.** Give each place a distinct pulse, instrument family, sound of contact and background. A short melodic interval or cadence can connect the score. An icy cable, a glazed roof in rain and a ship's winch should be identifiable with the screen hidden. On the mounted device, check the built-in speakers and headphones at matched levels. Compare a quiet passage, a close approach and a large event. Peak level and spectral differences alone cannot establish whether the mix feels good.

**Start each voice silent.** Set its gain to zero when creating it as well as scheduling the start of the envelope. A string or reed can enter halfway through a recording on a slur. In our 48 kHz mix the first sample of two viola entrances came through at full gain. Both clicks were almost invisible to a meter that averages over even a few milliseconds. Compare each sample with its two neighbors and inspect outliers. A real impact should have an attack, a body and a tail.

### Score the place and let the player interrupt

**Hear the place before the first action.** In Skyline the listener hears a piano melody, brushed percussion and the rain outside. The train belongs to the world. Its position changes when the viewer turns. The piano keeps its seat. In Kyoto, leave space between plucked notes for the rain chain and for the individual leaves hitting the stone. Mute the score, hide the screen and check whether the two streets still sound different.

**Give music and objects different clocks.** Write a whole tune with an opening, an answer, a change of register or harmony, and a return. Keep a tempo for every bar, including the quieter ending. On a change of scene, bring the next tune in on a nearby beat or subdivision. We allow up to a quarter second for the handoff and ease the old tune down. Play the touch immediately. Keep the musical position through a data refresh or replay, even if the scenery begins again.

**Measure where sound starts.** The clock on a crane belongs to its load and the landing belongs to that clock. Track the moving boat apart from the lighthouse. The helicopter can cross the valley while a tram approaches from the other side. Project the sources with the same view as their models, then test a turn, a close approach and a rapid reversal. Check late arrivals with a cold decoder. A delayed tap on the last exhibit must never sound like a new tap on this one.

**Listen after encoding.** Keep a short lead-in with each looping recording. Blend the tail into that lead-in and measure the join again after decoding at both 44.1 and 48 kHz. A decoder may keep the encoder delay. Offsets belong to the decoded buffer's sample rate. Check every clip in a shared file for bleed from its neighbors. On the Duo, a meter just before a muted output let us verify the three channels separately, a genuinely silent gap between taps, and shutdown on exit. It cannot tell us how well the built-in speakers carry the bass.

**Test the loop the player actually hears.** We joined the last sample to the first and still found a discontinuity on the Duo. At some offsets WebKit played one more sample from the recording after the loop. Leave a little room after every looping cut and put a copy of its first few repaired samples there. Render three passes through the join with the playback engine. Compare the samples on both sides of each wrap, in each ear. In our test the stray step disappeared at both sample rates.

**Let the last frame on screen own the sound.** On the trip from Harbor to Atlantic Light, the tug can keep chugging while the harbor is still visible. Fade it as the coast appears, even if the surf is still loading. Delay the surf file for fifteen seconds. The music and buttons should keep working and a retry should restore the sea without restarting the tune. Try the same trip with the environment muted. Turning it back on should never summon the tug at the lighthouse.

### Keep a moving light attached to its reflection

A steady headlight can still cast a flashing streak. In Skyline the mirror draws a smaller version of the car. A piece of glowing glass measured just 0.21 to 0.45 pixels across in that pass. It could fall between samples in one frame and cover a sample in the next. The wet road spread that small change into a much larger patch.

Keep the lens on the car. In the reflected car draw the glass surface and project the light separately onto the wet ground. Derive the pair of light positions from the same vehicle transform and heading as the headlights. Spread the reflected energy over a footprint at least as large as a pixel there. As the footprint widens, reduce the peak so the road does not brighten. Test front and rear lights, both travel directions, turns and partial occlusion. The lamp must never shine through a wall.

**Follow the bright patch.** Advance an identical drive one frame at a time. Sample the pavement just ahead of each lamp, excluding the bright source. For each pixel measure the absolute difference between this frame and the average of its two neighbors, or twice that value for the second difference. Use the same definition in both runs. Inspect a slow replay as well. A darker scene or a missing glint can score well on a flicker test.

In a 121-frame Metal run at 120 frames per second, the 99th percentile of the second difference on the two sides fell from 51 and 64 to 16 and 11 on an 8-bit scale. With temporal reconstruction it fell from 64 and 75 to 14 and 11. A separate camera filming the folded Duo also saw a reduction, with comparable mean brightness. Camera exposure, sampling rate and reflections in the glass affect that observation. Neither test establishes that every observer sees a perfectly steady image.

**Match the consequence to the event.** A fountain splash belongs to a particular jet. Subtract its flight time before starting the splash clock. Wrapping a negative age into the previous cycle made one of our jets splash 1.54 seconds too soon. Test the last visible bead, first splash and final ripple on both sides of the clock wrap. When alternating between nearby jets, blend the two light contributions along their boundary.

### Budget for the player as well as the picture

At 120 Hz a frame interval is 8.33 ms. Record display intervals, scene evaluation, submission, GPU duration by pass, camera cadence, hand inference, pose age at presentation, temperature state and available HDR headroom together. Leave tracking and audio running in the longest test. Time a steady empty view, a hand entering at the edge, a held hand, a gesture during a turn, a rapid change of scene and a return from the background. Keep the scene, resolution, brightness and fold fixed while comparing implementations. Interleave versions when the device is warming.

**Measured on this rig.** In a hot run, the camera often delivered 30 updates per second and the display reported 1.0× headroom. With the device cool and a fixed virtual eye we also saw about 2.90× current display headroom. These are different workloads. They do not establish the cause of a change or the brightness of a particular pixel. A recording converted to ordinary video cannot test the panel's highlights.

**Change the order as well as the settings.** At a measured optical opening of 124.3° we ran eight scenes for nine seconds each, then repeated them in reverse. The camera and hand detector ran against an empty view while a synthetic eye moved. The median frame rate after entry was near 120 in each first visit. On the way back Canyon fell to a median of 74, with one 0.7-second interval near 39. A separate 12-part Canyon test alternating no tracking, face only and face plus hands stayed near 120 in all three modes. The renderer adjusted scale in both tests. A single fast level does not predict a long session. Record the order of visits, actual scale, lighting and motion before attributing a slowdown to that level or to the camera.

**Separate a slow scene from a change in device state.** We repeated Crater Cove in eight 24-second blocks on the plugged-in phone, holding render scale at 60% per axis. During the change from fair to serious thermal pressure a block with face and hand tracking averaged 104 frames per second. Later blocks with both active reached 120 as the camera ran at 30 Hz and the hand detector at 15 Hz. The camera faced an empty seat. Log the camera cadence, hand inference time and missed presentations alongside the graphics times. Repeat with a player before drawing conclusions about input lag.

**Sample where the GPU works.** On this phone the most frequent fragment samples came from the ocean in Atlantic Light, the dunes in Canyon and the ship and yard program in Harbor. A sample can overlap work in a different pass. Use these counts to choose what to test, then time alternate versions on the same path. Check the previous frame's influence too. Removing distant sand under opaque water changed a few pixels at a steep opening, although the ordinary seated view matched exactly.

**Preserve the work that reaches the player.** Share a scene walk between panes where visibility and ordering are unchanged by render callbacks. Reuse storage for transforms and uniforms. Compare draw order, buffer bytes, resource lifetimes and hit results before relying on the speedup. For a shader optimization inspect stills, moving edges, reflections and both panes across the full fold range. For a tracker optimization compare time to the first valid action and missed and false gestures, including reentry at the image boundary. A fast empty view alone says little about play.

**Compare the same frame twice in each order.** A warm phone can change speed in the time it takes to reinstall the game. For an expensive material, keep the scene, eye, clock, render targets and sample count fixed. Draw the original and the candidate in the order A, B, B, A. On the next frame swap the order to B, A, A, B. Time each pass separately. Repeat with identical shaders in both slots to see how much variation the test itself produces. Check the saved images for differences, including at the steepest angle. Finally run the game normally. Drawing a frame four times changes temperature and cache behavior.

In Crater Cove, the seabed and waves extended well beyond the visible horizon. We kept their geometry and depth and let entire triangles known to be hidden skip detailed shading. Across 2,269 paired frames on the Duo at 60%, 82% and 100% per axis, the median reduction in warm main-pass time was about 6–7%. Two unchanged control scenes showed apparent differences of 0.7–1.5%. These measurements describe the cost of drawing the scene. They cannot predict how many frames reach the screen.

**Time the whole handoff.** When moving draw preparation to native code, measure from the first scene read through the last write into the renderer's buffer. Keep the same world moving in each version. In a Skyline trial on an M3 Mac the optimized C++ calculation took about 5 microseconds. Preparing and delivering the result took about 118 microseconds including that calculation. The first native version took about 205 microseconds in the same test. Caching unchanged resources and moving crown visibility and spray sizing into the same native call brought the median to 64 microseconds, with the slowest one percent starting at 82 microseconds. All 36 sampled HDR frames in that comparison matched the original renderer. Measure the feed, callbacks and resource bookkeeping before rewriting more math. A static benchmark misses work such as repositioning the lines connecting labels to moving objects.

**Repeat on the phone.** We ran twelve 21-second Skyline trials on the plugged-in Duo, interleaving JavaScript and three C++ versions at 60% per axis with the same simulated lean. The camera and hand detector ran without a tracked subject. After entry, at nominal temperature, median draw preparation fell from 1.42 milliseconds in JavaScript to 1.09 in the first port, 0.67 after optimizing packet assembly and 0.49 with caching. Median CPU rendering time fell from 3.77 to 3.12 milliseconds. All 28 sampled HDR image pairs and 2,520 tap queries agreed. The display was already close to its 120 Hz ceiling. Use the saved time as headroom for animation and tracking. Profile the main scene and final shading separately before promising higher resolution or longer battery life.

**Compare frames at the same temperature and camera rate.** Run a cold start in each build, reverse their order and repeat after warming the device. Keep the scene clock, eye path, brightness, HDR headroom and internal pixel count matched. Record delivered camera frames. On this Duo a 60 Hz request yielded about 60 Hz at nominal and fair thermal states but about 30 Hz at serious pressure. Keep the transition itself in a separate report. It can be the roughest part of play.

**Time the whole frame.** Record CPU work, GPU start and completion, and when the display actually shows each frame. A sum of sampled GPU passes can miss a stall. CPU and GPU work can overlap across frames. In Canyon, evaluating the birds' wing normals took less work in isolation, yet the median CPU interval for the whole frame rose in short trials. Longer traces showed stretches where unrelated tasks, including hand detection, also changed speed. Check time spent in each state, work per frame and late presentations before trading away detail.

**Use long visits as well as quick switches.** Compare a continuous trip through all the scenes with the sound on, then off. Repeat in reverse order. Short mute and unmute windows can catch a refill or the start of a new voice. In one four-tour trial on a hot Duo, the two trips with sound included both the fastest and the slowest trip. Log actual resolution and display intervals alongside CPU and GPU time. The renderer can quietly trade pixels for a steady frame rate.

**Make a bad shortcut fail the test.** Compare the actual geometry and texture contents as well as the draw commands. In one trial, keeping the same buffer handle across frames concealed changes to the label lines. Test a scene with one, two and several pages of objects. Move the eye and hinge, change the selection, change the display scale, replace the data and then return to the original scene. Check that every displayed buffer is current and unused assets are released. Inspect the finished image separately. A matching draw list alone cannot tell you how much an edge shimmers.

**Skip empty air without moving the smoke.** For a cloud or an eruption, keep the spacing of ray samples measured from the original entry point. Use tighter planes to choose the first and last sample indices. Restarting the sequence at the new boundary can make the cloud crawl when the player leans. Check the volume reached by interpolation around each occupied voxel, including the edges. In Crater Cove the shader reads only one channel of a two-channel turbulence map. Keeping every sample in the 64 × 64 × 64 volume and uploading just that channel cut the texture from 512 KiB to 256 KiB. The Prairie storm still uses both channels. Across 18 paired Metal frames at three folds, 811 of about 90 million output pixels changed by one code value and none changed by more. The small median saving on a Mac did not establish a gain on a hot phone.

**Test what the shader moves.** The engine decides whether a mesh is visible before the vertex shader moves it. Budget the widest combination of lean, growth and rotation, including motion in the opposite direction at the foot. At full extension our lighthouse roof rose 4.12 model units. Leveling its footing on the promontory put one edge beyond the original bounding sphere. Check the deformed vertices against the bound in world space, then test both cameras. Transparent pieces have an extra trap. Adding the same pieces to a sphere in a different order can change its center and radius, so invalidate computed bounds on a real reorder.

**Keep fixed parts fixed in memory.** Store the moving trolley after the fixed crane structure in the instance buffer. Update that tail only, with a separate record of which frames can still read older versions. After changing storage, missing an update or changing the length, copy the full range. In a three-buffer renderer, verify a changed part through at least two full rotations, including a frame that edits nothing.

**Track when the image was taken.** Carry the capture time and delivery time of each sample. A busy frame can hide two or three camera updates. Keep enough recent measurements to estimate velocity, plus a separate marker for the most recent loss of tracking. Never estimate across the loss. Before setting the seat, check each candidate against the intended presentation time. In a delayed batch, the newest position can be fresh while the first is too old. That one mistake moved the seated reference by 35 mm in a repeatable test.

**Keep the camera and the hand independent.** A player may look around while grabbing a piece. Estimate the eye from the face and use the hand to manipulate the piece. Show where a point will land, distinguish a hover from a grab, and give a short visual and audible acknowledgment on contact. If a hand crosses the face, hold the last reliable view. On recovery, ease the camera back, clear any half-finished action and require a fresh grab. Keep every action available by touch. Test pointing with the left and right hands, and test a missed grab just outside the screen before tuning the snap distance.

**Keep checking for a new hand.** A palm sweep can be over in a quarter of a second. In our 60 Hz replay the palm first appeared on frame 181. Sampling on 183, 186, 189, 192 and 195 gave 200 ms of travel. Starting on 186 gave 150 ms, too short for a 170 ms swipe. The image detector could have been perfect on every submitted frame and the gesture would still have failed. Keep the first sampling opportunity when the view has been empty. Save work inside the detector on demonstrably unchanged images. Test a short sweep in both directions at every possible arrival time between checks, including the 30 Hz camera cadence seen on warm devices.

**Include hard arrivals.** Test a hand coming from all four edges and a nearly stationary hand appearing as exposure adjusts. Repeat each against textured and smooth backgrounds with changing light and noise. For every frame let the full recognizer run and log whether an optimization would have skipped its first detection. Keep this test separate from measuring how often the recognizer can rest in an empty room. A good empty-room result says nothing about missed gestures.

**Measure a skip before enabling it.** In one run with a static empty view, a conservative check identified 115 of 200 scheduled searches as redundant. In a second, warmer run a low-contrast region kept the full recognizer active almost continuously. Across 21,888 offline input frames, the check kept all 4,513 frames where the reference detector found a hand, including 474 arrivals. Replaying the same inputs at both 15 and 20 checks per second preserved those detections. These figures compare a shortcut against the detector. They cannot tell us how often the detector itself missed a hand. More aggressive shortcuts lost detections. Repeat the comparison with real players, side lighting, sleeves, fingers partly offscreen and different camera exposures. Never promise a fixed multiplier from one quiet room.

## Experiments and design decisions

| Observation | Design lesson | Status |
| --- | --- | --- |
| A continuous virtual rail cut across the ship and Kyoto street and separated an eruption from its mountain. | Use a short rail, doorway, wing or pier where a crossing belongs. Let a nearby object obscure part of it. | Rendered. The global rail was rejected. |
| The crater plume could survive the glass-depth test while the peak disappeared. | Treat rock, vent, lava path, ash, flash, light and reflection as one connected assembly. Test the silhouette and the seam where it meets the water. | Rendered. Relief trials in progress. |
| A date could draw in front of a mesa while its supporting posts disappeared. A tap could hit a different date. | Keep supports and picks attached to the visible object. Sweep the row through the entire turn, especially near edge-on views. | Fixed in the Canyon prototype and rechecked with projected taps. |
| An automatic sweep can move a target under a finger. | Give aiming priority, hold the presented pose through selection and cancel pending motion across pauses and scene changes. Keep a stationary mode and honor Reduce Motion. | The first two-eye trial found the motion distracting. The gentler setting passed the mechanical checks. |

## Evidence to keep separate

A synthetic eye path is repeatable. An external camera can measure the actual glass and visible seams. A live person can report whether a miniature feels raised, stable and comfortable with both eyes open. Use all three. Work from device captures for real display behavior and from linear render targets for highlight energy. A clipped phone photograph cannot measure HDR headroom.

**Research leads.** [Francone and Nigay](https://iihm.imag.fr/publs/2011/IHM2001-FranconeNigay.pdf) describe mobile head-coupled perspective. [Generalized projection](https://psychopy.org/api/tools/viewtools.html) supplies a reference for off-axis geometry. [Cyclopean Eye](https://www.jstage.jst.go.jp/article/iieej/50/4/50_550/_article/-char/en) motivates testing the viewpoint with both eyes open. [Frame-Break](https://www.jstage.jst.go.jp/article/iieej/54/4/54_405/_article/-char/en) motivates selective overlap at a virtual edge. [D-MO](https://iihm.imag.fr/publs/2026/CHI2026-Coutant-D-MO.pdf) and [Pointing at Wiggle 3D Displays](https://iihm.imag.fr/publs/2018/author_version.pdf) inform our separate depth and targeting trials. Their study settings do not establish an ideal amplitude or frequency for the Duo.
