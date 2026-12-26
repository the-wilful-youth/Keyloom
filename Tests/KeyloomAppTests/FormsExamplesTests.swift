@testable import KeyloomTemplates
import Testing
@testable import KeyloomApp

@Suite @MainActor
struct FormsExamplesTests {
    @Test func headerFallsBackToShortcut() {
        #expect(FormView.headerTitle(title: "Invoice line", shortcut: ";line") == "Invoice line")
        #expect(FormView.headerTitle(title: "", shortcut: ";line") == ";line")
    }

    @MainActor @Test func initialFocusFindsTheFirstVisibleTextEntryControl() {
        let checkbox = TemplateField(name: "toggle", kind: .checkbox)
        let multiline = TemplateField(name: "details", kind: .multiline)
        let number = TemplateField(name: "count", kind: .number)
        #expect(FormSections.initialTextField(in: [checkbox, multiline, number]) == "details")
        #expect(FormSections.initialTextField(in: [checkbox, number]) == "count")
        #expect(FormSections.initialTextField(in: [checkbox]) == nil)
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
