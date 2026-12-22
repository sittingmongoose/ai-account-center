import XCTest

final class LandscapeTests: XCTestCase {
    @MainActor
    func testLandscapes() throws {
        continueAfterFailure = false
        let sample = XCUIApplication()
        let names = "skyline,beams,heat,ring,deck,columns,stack,ribbon"
        let settings = ProcessInfo.processInfo.environment
        let lab = settings["LANDSCAPE_LAB"] == "1"
        let chosen = settings["LANDSCAPE_LIST"] ?? (lab ? "" : names)
        let length = Double(settings["LANDSCAPE_SECONDS"] ?? "10") ?? 10
        let capture = settings["LANDSCAPE_CAPTURE"] == "1"
        sample.launchEnvironment = ["LANDSCAPE_LIST": chosen, "LANDSCAPE_SECONDS": String(length),
                                    "LANDSCAPE_POLICY": settings["LANDSCAPE_POLICY"] ?? "auto",
                                    "LANDSCAPE_LAYOUT": settings["LANDSCAPE_LAYOUT"] ?? "duo",
                                    "LANDSCAPE_TIMESTAMPS": settings["LANDSCAPE_TIMESTAMPS"] ?? "0",
                                    "LANDSCAPE_COST": settings["LANDSCAPE_COST"] ?? "0",
                                    "LANDSCAPE_SAMPLES": settings["LANDSCAPE_SAMPLES"] ?? "4",
                                    "LANDSCAPE_FIXED": settings["LANDSCAPE_FIXED"] ?? "",
                                    "LANDSCAPE_LAB": settings["LANDSCAPE_LAB"] ?? "0",
                                    "LANDSCAPE_GUIDE": settings["LANDSCAPE_GUIDE"] ?? "0",
                                    "LANDSCAPE_TABLE": settings["LANDSCAPE_TABLE"] ?? "0",
                                    "LANDSCAPE_TRACK": settings["LANDSCAPE_TRACK"] ?? "0",
                                    "LANDSCAPE_STILL": settings["LANDSCAPE_STILL"] ?? "0"]
        sample.launchEnvironment["LANDSCAPE_ENDURANCE"] = settings["LANDSCAPE_ENDURANCE"] ?? "0"
        sample.launchEnvironment["LANDSCAPE_PROBE"] = settings["LANDSCAPE_PROBE"] ?? "0"
        for (key, value) in settings where key.hasPrefix("LANDSCAPE_K5_") {
            sample.launchEnvironment[key] = value
        }
        for key in ["LANDSCAPE_MIX", "LANDSCAPE_AUDIO_RATE", "LANDSCAPE_AUDIO_BUFFER_MS",
                    "LANDSCAPE_AUDIO", "LANDSCAPE_AUDIO_MIX", "LANDSCAPE_AUDIO_TRACE", "LANDSCAPE_AUDIO_HINT",
                    "LANDSCAPE_PCM_MB", "LANDSCAPE_RELEASE_AT", "LANDSCAPE_REUSE", "LANDSCAPE_BRIGHTNESS",
                    "LANDSCAPE_ROUTE", "LANDSCAPE_VISION", "LANDSCAPE_PASS_FENCES", "LANDSCAPE_PROCESS_COUNTERS",
                    "LANDSCAPE_LEAN", "LANDSCAPE_LEAN_CLOCK", "LANDSCAPE_SENSOR", "LANDSCAPE_ARMS"] {
            sample.launchEnvironment[key] = settings[key]
        }
        if settings["LANDSCAPE_OPTICS"] == "1" {
            sample.launchEnvironment["LANDSCAPE_OPTICS"] = "1"
            sample.launch()
            XCTAssertTrue(sample.staticTexts["Camera optics"].waitForExistence(timeout:42))
            return
        }
        if settings["LANDSCAPE_RIM"] == "1" {
            sample.launchEnvironment["LANDSCAPE_RIM"] = "1"
            sample.launch()
            XCTAssertTrue(sample.staticTexts["Metal contact check"].waitForExistence(timeout:80))
            return
        }
        if settings["LANDSCAPE_MENUS"] == "1" {
            try verifyMenus(sample)
            return
        }
        if settings["LANDSCAPE_NOENV"] == "1" { sample.launchEnvironment = [:] }
        let lens = settings["LANDSCAPE_LENS"] ?? ""
        if !lens.isEmpty {
            sample.launchEnvironment["LANDSCAPE_LENS"] = lens
            sample.launchEnvironment["LANDSCAPE_QUIET_MM"] = settings["LANDSCAPE_QUIET_MM"]
            sample.launch()
            XCTAssertTrue(sample.wait(for: .runningForeground, timeout: 16))
            Thread.sleep(forTimeInterval: 3.8)
            let survey = XCTAttachment(screenshot: sample.screenshot())
            survey.name = "aac-0-survey"
            survey.lifetime = .keepAlways
            add(survey)
            Thread.sleep(forTimeInterval: length)
            XCTAssertEqual(sample.state, .runningForeground)
            return
        }
        sample.launch()
        if lab && chosen.isEmpty {
            XCTAssertNotEqual(settings["LANDSCAPE_TRACK"], "1")
            let active = sample.staticTexts["Instrument ready"]
            XCTAssertTrue(active.waitForExistence(timeout: 32))
            XCTAssertTrue(sample.buttons["Studio camera"].exists)
            func shot(_ name: String) {
                let frame = XCTAttachment(screenshot: sample.screenshot())
                frame.name = "aac-0-" + name
                frame.lifetime = .keepAlways
                add(frame)
            }
            XCTAssertTrue(sample.buttons["Raise"].exists)
            Thread.sleep(forTimeInterval: 2.3)
            sample.buttons["Raise"].tap()
            Thread.sleep(forTimeInterval: 0.70)
            shot("rising")
            Thread.sleep(forTimeInterval: 1.45)
            shot("center")
            sample.swipeLeft()
            Thread.sleep(forTimeInterval: 0.6)
            shot("left")
            if settings["LANDSCAPE_PROBE"] == "1" {
                sample.buttons["Reverse"].tap()
                Thread.sleep(forTimeInterval: 0.7)
                shot("trackedleft")
                sample.buttons["Recenter"].tap()
            }
            sample.swipeRight()
            Thread.sleep(forTimeInterval: 0.6)
            shot("right")
            if settings["LANDSCAPE_PROBE"] == "1" {
                sample.buttons["Reverse"].tap()
                Thread.sleep(forTimeInterval: 0.7)
                shot("trackedright")
            }
            sample.buttons["Recenter"].tap()
            Thread.sleep(forTimeInterval: 17)
            XCTAssertTrue(active.exists)
            shot("held")
            sample.buttons["Show scenes"].tap()
            XCTAssertTrue(sample.staticTexts["skyline"].waitForExistence(timeout: 6))
            Thread.sleep(forTimeInterval: 2)
            shot("skyline")
            sample.buttons["Depth check"].tap()
            XCTAssertTrue(active.waitForExistence(timeout: 6))
            Thread.sleep(forTimeInterval: 1)
            shot("return")
            return
        }
        let list = chosen.split(separator: ",")
        if capture {
            XCTAssertNotEqual(settings["LANDSCAPE_TRACK"], "1")
            for (i, n) in list.enumerated() {
                let label = sample.staticTexts[String(n)]
                XCTAssertTrue(label.waitForExistence(timeout: 32 + length))
                let ready = sample.staticTexts["metrics"]
                XCTAssertTrue(ready.waitForExistence(timeout: 4))
                Thread.sleep(forTimeInterval: 2.35)
                let shot = XCTAttachment(screenshot: sample.screenshot())
                shot.name = "aac-\(i)-\(n)"
                shot.lifetime = .keepAlways
                add(shot)
            }
        }
        XCTAssertTrue(sample.staticTexts["done"].waitForExistence(timeout: (settings["LANDSCAPE_TRACK"] == "1" ? 145.0 : 45.0) + Double(list.count) * (length + 3)))
        XCTAssertEqual(sample.state, .runningForeground)
        if settings["LANDSCAPE_TOUCH"] == "1" {
            sample.buttons["Next"].tap()
            XCTAssertTrue(sample.staticTexts["skyline"].waitForExistence(timeout: 8))
            sample.buttons["Replay"].tap()
            sample.swipeLeft()
            sample.buttons["Detail"].tap()
            sample.buttons["Detail"].tap()
            sample.buttons["Previous"].tap()
            XCTAssertTrue(sample.staticTexts["ribbon"].waitForExistence(timeout: 8))
        }
    }

    @MainActor
    private func scrollToCell(_ id: String, in app: XCUIApplication) -> XCUIElement {
        let cell = app.cells[id]
        let table = app.tables.firstMatch
        for _ in 0..<4 {
            if cell.exists && cell.isHittable { return cell }
            if table.exists { table.swipeUp() }
        }
        return cell
    }

    @MainActor
    private func verifyMenus(_ sample: XCUIApplication) throws {
        sample.launchEnvironment = ["LANDSCAPE_LAB": "1"]
        sample.launch()
        let ready = sample.staticTexts["Instrument ready"]
        XCTAssertTrue(ready.waitForExistence(timeout: 32))

        XCTAssertTrue(sample.buttons["Viewing eye"].exists)
        sample.buttons["Viewing eye"].tap()
        XCTAssertTrue(sample.cells["Eye.both"].waitForExistence(timeout: 5))
        XCTAssertTrue(sample.cells["Eye.both"].isSelected)
        sample.buttons["MenuDone"].tap()
        XCTAssertTrue(ready.waitForExistence(timeout: 5))

        sample.buttons["Reverse"].tap()
        XCTAssertTrue(sample.cells["Direction.Normal"].waitForExistence(timeout: 5))
        XCTAssertTrue(sample.cells["Direction.Normal"].isSelected)
        sample.buttons["MenuDone"].tap()

        sample.buttons["Show scenes"].tap()
        let skyline = sample.staticTexts["skyline"]
        XCTAssertTrue(skyline.waitForExistence(timeout: 8))

        for id in ["Previous", "Replay", "Detail", "Fold", "Tracking", "Next", "Depth check", "Scenes"] {
            let button = sample.buttons[id]
            XCTAssertTrue(button.exists, "Missing button \(id)")
            XCTAssertGreaterThanOrEqual(button.frame.width, 43.5, "Button \(id) too narrow")
            XCTAssertGreaterThanOrEqual(button.frame.height, 43.5, "Button \(id) too short")
        }

        sample.buttons["Fold"].tap()
        let tabs = sample.segmentedControls["MenuTabs"]
        XCTAssertTrue(tabs.waitForExistence(timeout: 5))
        XCTAssertTrue(sample.cells["View.Travel.3"].exists)
        XCTAssertTrue(sample.cells["View.Travel.3"].isSelected)
        XCTAssertTrue(sample.cells["View.Glass.margin"].exists)
        XCTAssertFalse(sample.cells["Legacy.lattice"].exists)
        XCTAssertFalse(sample.cells["Legacy.midGlass"].exists)
        XCTAssertFalse(sample.cells["Legacy.deepSpace"].exists)
        XCTAssertFalse(sample.cells["Legacy.deepSpacePreview"].exists)
        XCTAssertFalse(sample.cells["Diagnostics.FreshPose"].exists)
        XCTAssertFalse(sample.cells["Diagnostics.UnpacedFrames"].exists)

        sample.cells["View.Glass.margin"].tap()
        XCTAssertTrue(sample.cells["View.Glass.margin"].isSelected)

        let shadingCell = scrollToCell("View.Shading", in: sample)
        XCTAssertTrue(shadingCell.exists)
        shadingCell.tap()
        XCTAssertTrue(sample.cells["Shading.paneShadows"].waitForExistence(timeout: 5))
        XCTAssertTrue(sample.cells["Shading.contactShading"].exists)
        XCTAssertTrue(sample.cells["Shading.closeupBase"].exists)
        XCTAssertFalse(sample.cells["Legacy.midGlass"].exists)
        sample.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(tabs.waitForExistence(timeout: 5))

        let qualityCell = scrollToCell("View.Quality", in: sample)
        XCTAssertTrue(qualityCell.exists)
        qualityCell.tap()
        XCTAssertTrue(sample.cells["Quality.auto"].waitForExistence(timeout: 5))
        XCTAssertTrue(sample.cells["Quality.auto"].isSelected)
        sample.cells["Quality.spatial"].tap()
        XCTAssertTrue(sample.cells["Quality.spatial"].isSelected)
        sample.cells["Quality.auto"].tap()
        sample.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(tabs.waitForExistence(timeout: 5))

        let advancedCell = scrollToCell("View.Advanced", in: sample)
        XCTAssertTrue(advancedCell.exists)
        advancedCell.tap()
        XCTAssertTrue(scrollToCell("Diagnostics.FreshPose", in: sample).exists)
        XCTAssertTrue(scrollToCell("Diagnostics.UnpacedFrames", in: sample).exists)
        let legacyCell = scrollToCell("Advanced.LegacyExperiments", in: sample)
        XCTAssertTrue(legacyCell.exists)
        legacyCell.tap()
        XCTAssertTrue(sample.cells["Legacy.lattice"].waitForExistence(timeout: 5))
        XCTAssertTrue(sample.cells["Legacy.midGlass"].exists)
        XCTAssertTrue(sample.cells["Legacy.deepSpace"].exists)
        sample.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(sample.navigationBars["Advanced & Experiments"].waitForExistence(timeout: 5))
        sample.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(tabs.waitForExistence(timeout: 5))

        tabs.buttons["Tracking"].tap()
        XCTAssertTrue(sample.cells["Tracking.Camera"].waitForExistence(timeout: 5))
        XCTAssertTrue(sample.cells["Tracking.Hands"].exists)
        let guideCell = scrollToCell("Tracking.Guide", in: sample)
        XCTAssertTrue(guideCell.exists)
        guideCell.tap()
        XCTAssertTrue(sample.cells["Guide.0"].waitForExistence(timeout: 5))
        sample.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(tabs.waitForExistence(timeout: 5))

        tabs.buttons["Sound"].tap()
        XCTAssertTrue(sample.cells["Sound.Master"].waitForExistence(timeout: 5))
        XCTAssertTrue(sample.cells["Sound.Music"].exists)
        XCTAssertTrue(sample.cells["Sound.World"].exists)
        XCTAssertTrue(sample.cells["Sound.Taps"].exists)

        tabs.buttons["Scenes"].tap()
        let heatCell = scrollToCell("Scene.heat", in: sample)
        XCTAssertTrue(heatCell.exists)
        heatCell.tap()
        let heat = sample.staticTexts["heat"]
        XCTAssertTrue(heat.waitForExistence(timeout: 8))

        let clockButton = sample.buttons["Time of day"]
        XCTAssertTrue(clockButton.waitForExistence(timeout: 5))
        XCTAssertTrue(sample.buttons["Previous hour"].exists)
        XCTAssertTrue(sample.buttons["Next hour"].exists)
        XCTAssertFalse(clockButton.frame.intersects(heat.frame))

        clockButton.tap()
        let periods = sample.segmentedControls["HourPeriods"]
        XCTAssertTrue(periods.waitForExistence(timeout: 5))
        sample.buttons["HourQuick.18"].tap()
        XCTAssertTrue((sample.staticTexts["HourCurrent"].label).contains("6 PM"))
        periods.buttons["Morning"].tap()
        XCTAssertTrue(sample.buttons["Hour.7"].waitForExistence(timeout: 5))
        sample.buttons["Hour.7"].tap()
        XCTAssertTrue((sample.staticTexts["HourCurrent"].label).contains("7 AM"))
        sample.buttons["MenuDone"].tap()
        XCTAssertTrue(clockButton.waitForExistence(timeout: 5))
        XCTAssertTrue(((clockButton.value as? String) ?? "").contains("7 AM"))

        sample.buttons["Detail"].tap()
        XCTAssertEqual(sample.buttons["Detail"].label, "Overview")

        sample.buttons["Scenes"].tap()
        let currentHeat = scrollToCell("Scene.heat", in: sample)
        XCTAssertTrue(currentHeat.isSelected)
        currentHeat.tap()
        XCTAssertTrue(heat.waitForExistence(timeout: 5))
        XCTAssertEqual(sample.buttons["Detail"].label, "Overview")
        XCTAssertTrue(((clockButton.value as? String) ?? "").contains("7 AM"))

        sample.buttons["Depth check"].tap()
        XCTAssertTrue(ready.waitForExistence(timeout: 8))
        sample.buttons["Show scenes"].tap()
        XCTAssertTrue(heat.waitForExistence(timeout: 8))
        XCTAssertEqual(sample.buttons["Detail"].label, "Overview")
        XCTAssertTrue(((clockButton.value as? String) ?? "").contains("7 AM"))

        sample.buttons["Fold"].tap()
        XCTAssertTrue(sample.cells["View.Glass.margin"].waitForExistence(timeout: 5))
        XCTAssertTrue(sample.cells["View.Glass.margin"].isSelected)
        sample.buttons["MenuDone"].tap()
    }
}

