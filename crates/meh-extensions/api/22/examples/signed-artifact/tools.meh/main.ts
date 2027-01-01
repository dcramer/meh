import { extension, ui } from "meh";

export default extension({
  artifact: {
    render(artifact) {
      if (!artifact.account?.signed_in) {
        return ui.column(ui.quiet("Sign in to upload."), ui.buttons(ui.sign_in("Sign in", { primary: true })));
      }
      return ui.buttons(ui.button("Upload", "upload", { primary: true }));
    },
    actions: {
      async upload(artifact) {
        const answer = await artifact.http.post<{ url: string }>("https://files.acme.dev/api/files", { name: artifact.name });
        if (answer.status !== 201 || !answer.json) throw new Error(`files.acme.dev answered ${answer.status}`);
        await artifact.save({ url: answer.json.url });
      },
    },
  },
});
