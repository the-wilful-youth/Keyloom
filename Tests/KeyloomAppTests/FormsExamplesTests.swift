@testable import KeyloomTemplates
import Testing
@testable import KeyloomApp

@Suite
struct FormsExamplesTests {
    @Test func headerFallsBackToShortcut() {
        #expect(FormView.headerTitle(title: "Invoice line", shortcut: ";line") == "Invoice line")
        #expect(FormView.headerTitle(title: "", shortcut: ";line") == ";line")
    }

    @Test func summaryListsFieldLabelsInOrder() {
        let example = TemplateExample(title: "T", shortcut: ";t", category: "Email",
                                      source: "Hi {field:name|there|label=First name}, {field:topic}")
        #expect(ExampleSummary.text(for: example) == "Email · Asks for First name, topic")
    }

    @Test func summaryWithoutFieldsIsTheCategory() {
        let example = TemplateExample(title: "T", shortcut: ";t", category: "Dates", source: "Today")
        #expect(ExampleSummary.text(for: example) == "Dates")
    }

    @Test func everyExampleHasASummary() {
        for example in TemplateExamples.all { #expect(ExampleSummary.text(for: example).hasPrefix(example.category)) }
    }
}
