// The form the observation harness starts. It writes its window handles on standard output, then
// answers one line per line read: "text" gives the text box's text, "selected" the combo box's
// item. It closes when standard input ends, so it never outlives the test that started it.
using System;
using System.Drawing;
using System.Threading;
using System.Windows.Forms;

internal static class Program
{
    [STAThread]
    private static void Main()
    {
        var text = new TextBox { Name = "txtFile", Text = "w1", Bounds = new Rectangle(10, 10, 150, 24) };
        var save = new Button { Name = "btnSave", Text = "Save", Bounds = new Rectangle(10, 50, 80, 24) };
        var type = new ComboBox
        {
            Name = "cboType",
            DropDownStyle = ComboBoxStyle.DropDownList,
            Bounds = new Rectangle(10, 90, 150, 24),
        };
        type.Items.AddRange(new object[] { "A", "B" });
        var form = new Form
        {
            Text = "Motus AutoItX observe F6",
            StartPosition = FormStartPosition.Manual,
            Location = new Point(60, 60),
            ClientSize = new Size(400, 200),
        };
        form.Controls.AddRange(new Control[] { text, save, type });
        form.Shown += (sender, args) =>
        {
            Console.Out.WriteLine("form={0}", form.Handle.ToInt64());
            foreach (Control control in new Control[] { text, save, type })
            {
                Console.Out.WriteLine("{0}={1}", control.Name, control.Handle.ToInt64());
            }
            Console.Out.WriteLine("ready");
            Console.Out.Flush();
            new Thread(() => Answer(form, text, type)) { IsBackground = true }.Start();
        };
        Application.Run(form);
    }

    private static void Answer(Form form, TextBox text, ComboBox type)
    {
        string line;
        while ((line = Console.In.ReadLine()) != null)
        {
            var asked = line;
            var answer = (string)form.Invoke(new Func<string>(
                () => asked == "text" ? text.Text : type.SelectedItem as string ?? "(none)"));
            Console.Out.WriteLine(answer);
            Console.Out.Flush();
        }
        form.BeginInvoke(new Action(form.Close));
    }
}
